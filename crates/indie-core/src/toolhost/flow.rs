//! The physical-design tools (task 6F): `list_flow_steps`, `read_step_log`, `compare_runs`,
//! `run_flow`, `explore_config` and `propose_config_change`.
//!
//! Rules that hold for all of them (CLAUDE.md rule 4):
//! - They are declared in `specs()`, so `call_allowlisted` checks them like every other tool.
//! - Paths go through `resolve_within_root`; step logs come from the run directories of this
//!   project only.
//! - Nothing writes a file. `propose_config_change` returns an `indie.toml` diff; `explore_config`
//!   overrides settings in memory for its runs and never edits `indie.toml`.
//! - `run_flow` and `explore_config` have hard budgets: a number of runs per tool host
//!   (`[agent] flow_max_runs`, `explore_max_runs`, the latter 0 = off) and a wall-clock limit per
//!   run (`[agent] flow_timeout_s`); both end in a cancelled process tree.
//! - A design that fails the flow is a normal result (`is_error: false`, `data.ok == false`).

use std::sync::atomic::{AtomicU32, Ordering};

use indie_flow::explain::{self, Explanation};
use indie_flow::history::{self, RunIndex};
use indie_flow::librelane::{classic_steps, resolve_step_id};
use indie_flow::orfs::orfs_steps;
use indie_flow::variables::{self, Level};
use indie_flow::{EngineKind, FlowResult, StepInfo, select_engine};
use indie_toolhost::edit::make_edit;
use indie_toolhost::paths::resolve_within_root;
use indie_toolhost::{CancelToken, Effect, ToolResult, ToolSpec};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::ops::locate_run;
use super::util::{MAX_OUTPUT_BYTES, cap_with_marker, clip_line, parse_input, tail_lines};
use super::{object_schema, spec};
use crate::Workspace;
use crate::flowrun::{
    CLOCK_PERIOD_KEY, FlowFactory, StepRange, default_factory, run_prepared, with_deadline,
};

const DEFAULT_FLOW_RUNS: u32 = 5;
const DEFAULT_TIMEOUT_S: u64 = 3600;
const MAX_VARIANTS: usize = 8;
const MAX_VARS_PER_VARIANT: usize = 3;
const MAX_CHANGES: usize = 8;
const DEFAULT_LOG_LINES: usize = 150;
const MAX_LOG_LINES: usize = 400;
const MAX_LOG_READ: u64 = 16 << 20;
/// Settings that indie derives from other `indie.toml` keys; setting them in `[flow.config]`
/// would create a second source of truth.
const DERIVED: &[(&str, &str)] = &[
    ("DESIGN_NAME", "top"),
    ("DESIGN_NICKNAME", "top"),
    ("CLOCK_PORT", "clock_port"),
    ("CLOCK_PERIOD", "clock_period_ns"),
    ("VERILOG_FILES", "[sources] rtl"),
    ("SDC_FILE", "[constraints]"),
    ("PLATFORM", "[pdk] name"),
];

/// The run counters and the flow factory of one tool host.
pub(super) struct FlowState {
    factory: FlowFactory,
    flow_runs: AtomicU32,
    explore_runs: AtomicU32,
}

impl FlowState {
    pub(super) fn new() -> Self {
        Self::with_factory(default_factory())
    }

    pub(super) fn with_factory(factory: FlowFactory) -> Self {
        Self {
            factory,
            flow_runs: AtomicU32::new(0),
            explore_runs: AtomicU32::new(0),
        }
    }
}

pub(super) fn specs() -> (Vec<ToolSpec>, Vec<ToolSpec>, ToolSpec) {
    let runs = vec![
        spec(
            "run_flow",
            Effect::RunsTools,
            "Run the RTL-to-GDS flow (floorplan, placement, clock tree, routing, signoff checks; \
             LibreLane for fabrication PDKs, OpenROAD-flow-scripts for learning PDKs) on the open \
             project. It takes minutes. `to` stops after a step, `from` restarts at a step and reuses \
             the latest run for the steps before it, `skip` leaves optional steps out; step names are \
             ids from `list_flow_steps` or the part after the dot ('cts'). A design that fails the \
             flow is a normal result: the answer names the failed step and, when the log matches a \
             known problem, a plain-English cause and settings to try. Then read the step with \
             `read_step_log` and use `propose_config_change`. The number of runs per session and \
             the time per run are limited. Creates runs/flow/<timestamp>/.",
            object_schema(
                json!({
                    "from": {"type": "string", "description": "Step to start at (reuses the latest flow run for earlier steps)."},
                    "to": {"type": "string", "description": "Step to stop after, e.g. 'Floorplan' or 'cts'."},
                    "skip": {"type": "array", "items": {"type": "string"}, "maxItems": 20, "description": "Optional steps to leave out."},
                }),
                &[],
            ),
        ),
        spec(
            "explore_config",
            Effect::RunsTools,
            "Try up to 8 variants of a few flow settings and return a ranked table (passed first, \
             then best setup slack, then smallest area). Each variant is a full flow run with \
             those settings overriding `[flow.config]` (`clock_period_ns` may be varied too); \
             indie.toml is never changed: use `propose_config_change` for the winner. Disabled \
             unless the user set `explore_max_runs` in `[agent]` of indie.toml; that number is the \
             most runs per session. Each variant is limited to 3 settings.",
            object_schema(
                json!({
                    "variants": {
                        "type": "array", "minItems": 1, "maxItems": MAX_VARIANTS,
                        "items": {"type": "object", "minProperties": 1, "maxProperties": MAX_VARS_PER_VARIANT,
                                  "description": "Setting name -> value, e.g. {\"FP_CORE_UTIL\": \"40\"}."},
                    },
                    "to": {"type": "string", "description": "Stop each run after this step."},
                    "from": {"type": "string", "description": "Start each run at this step (reuses the latest flow run)."},
                }),
                &["variants"],
            ),
        ),
    ];
    let readers = vec![
        spec(
            "list_flow_steps",
            Effect::ReadOnly,
            "List the steps of the project's flow in order (LibreLane's Classic flow or the six \
             ORFS stages, chosen by the PDK), marking optional steps. With a run (default: the \
             latest flow run, if any) each step also shows its result: ok, warn, fail or skipped. \
             Runs nothing. Use the ids with `run_flow` and `read_step_log`.",
            object_schema(
                json!({"run_id": {"type": "string", "pattern": "^[A-Za-z0-9_-]+$", "description": "A runs/flow/ directory name. Default: the latest."}}),
                &[],
            ),
        ),
        spec(
            "read_step_log",
            Effect::ReadOnly,
            "Read the log of one flow step from a flow run: the last `lines` lines (default 150, \
             at most 400) or, with `start_line`, that many lines from there. Errors are usually at \
             the end. The answer also lists known causes found in the whole log, with settings to \
             try. Steps without a log of their own (the checker steps) show the run's error.log. \
             Only logs inside this project's runs/ are read.",
            object_schema(
                json!({
                    "step": {"type": "string", "description": "Step id or the part after the dot, e.g. 'OpenROAD.GlobalPlacement' or 'floorplan'."},
                    "run_id": {"type": "string", "pattern": "^[A-Za-z0-9_-]+$", "description": "A runs/flow/ directory name. Default: the latest."},
                    "lines": {"type": "integer", "minimum": 1, "maximum": MAX_LOG_LINES, "description": "How many lines (default 150)."},
                    "start_line": {"type": "integer", "minimum": 1, "description": "Read forward from this line instead of the end."},
                    "file": {"type": "string", "description": "When a step has several logs (per-corner STA logs), the file name from the list."},
                }),
                &["step"],
            ),
        ),
        spec(
            "compare_runs",
            Effect::ReadOnly,
            "Compare two recorded runs of the same operation (for example two flow runs): changed \
             metrics with a verdict (better or worse), status, tool versions and config files that \
             differ. Runs are 'flow/latest', 'flow/latest~1' or 'flow/<timestamp>'. Read only.",
            object_schema(
                json!({
                    "a": {"type": "string", "minLength": 1, "maxLength": 100, "description": "The baseline run, e.g. 'flow/latest~1'."},
                    "b": {"type": "string", "minLength": 1, "maxLength": 100, "description": "The run to judge against it, e.g. 'flow/latest'."},
                }),
                &["a", "b"],
            ),
        ),
    ];
    let propose = spec(
        "propose_config_change",
        Effect::ProposesChanges,
        "Propose changing flow settings in indie.toml: `[flow.config]` variables (LibreLane or \
         ORFS names, values as text such as \"40\" or \"true\"), plus `clock_period_ns` and \
         `clock_port` from [constraints] and `top` from [project]. Returns a diff for the user to \
         review; NOTHING is written until the user approves. Values are checked against the \
         engine's variable list; unknown names and wrong types are refused. Comments in indie.toml \
         are kept. Give a short `rationale`.",
        object_schema(
            json!({
                "changes": {
                    "type": "array", "minItems": 1, "maxItems": MAX_CHANGES,
                    "items": object_schema(json!({
                        "variable": {"type": "string", "minLength": 1, "maxLength": 64},
                        "value": {"type": "string", "maxLength": 200, "description": "TOML syntax or plain text: 40, 0.5, true, \"x\"."},
                    }), &["variable", "value"]),
                },
                "rationale": {"type": "string", "minLength": 1, "description": "One or two sentences on why."},
            }),
            &["changes", "rationale"],
        ),
    );
    (runs, readers, propose)
}

// ---- shared helpers ----

fn flow_context(
    ws: &Workspace,
) -> Result<(EngineKind, Option<&'static str>, Vec<StepInfo>), ToolResult> {
    let m = &ws.project.manifest;
    let pdk_name = m.pdk.as_ref().map(|p| p.name.as_str()).ok_or_else(|| {
        ToolResult::error("indie.toml has no [pdk] section, so there is no flow to run")
    })?;
    let pdk = indie_pdk::Catalog::embedded()
        .find(pdk_name)
        .map_err(|e| ToolResult::error(format!("{e:#}")))?;
    let setting = m.flow.clone().unwrap_or_default().engine;
    let engine = select_engine(&setting, pdk).map_err(|e| ToolResult::error(format!("{e:#}")))?;
    let steps = match engine {
        EngineKind::Librelane => classic_steps(),
        EngineKind::Orfs => orfs_steps(),
    };
    Ok((engine, pdk.class.banner(), steps))
}

fn rel(ws: &Workspace, p: &std::path::Path) -> String {
    p.strip_prefix(ws.project.root())
        .map(|r| r.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| ws.project.display_path(p).into_owned())
}

fn timeout_s(ws: &Workspace) -> u64 {
    ws.project
        .manifest
        .agent
        .as_ref()
        .and_then(|a| a.flow_timeout_s)
        .map_or(DEFAULT_TIMEOUT_S, |s| u64::from(s.max(1)))
}

/// Takes one run from a budget. Returns false when it is used up.
fn take(counter: &AtomicU32, max: u32) -> bool {
    counter
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
            (n < max).then_some(n + 1)
        })
        .is_ok()
}

fn fmt_opt(v: Option<f64>, unit: &str) -> String {
    v.map_or("-".to_string(), |x| format!("{x:.3}{unit}"))
}

// ---- list_flow_steps ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListStepsInput {
    run_id: Option<String>,
}

pub(super) fn list_flow_steps(ws: &Workspace, input: &Value) -> ToolResult {
    let args: ListStepsInput = match parse_input("list_flow_steps", input) {
        Ok(a) => a,
        Err(e) => return e,
    };
    let (engine, banner, steps) = match flow_context(ws) {
        Ok(c) => c,
        Err(e) => return e,
    };
    // No run yet is fine; a named run that does not exist is an error.
    let run = match locate_run(ws, "flow", args.run_id.as_deref()) {
        Ok((dir, id)) => Some((dir, id)),
        Err(e) if args.run_id.is_some() => return e,
        Err(_) => None,
    };
    let states: std::collections::HashMap<String, (String, u64)> = run
        .as_ref()
        .and_then(|(dir, _)| std::fs::read_to_string(dir.join("run.json")).ok())
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["flow"]["steps"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|s| {
            Some((
                s["id"].as_str()?.to_string(),
                (
                    s["state"].as_str()?.to_string(),
                    s["duration_ms"].as_u64().unwrap_or(0),
                ),
            ))
        })
        .collect();
    let mut text = format!(
        "{} flow, {} steps{}\n",
        engine.id(),
        steps.len(),
        run.as_ref()
            .map(|(_, id)| format!(", results of run {id}"))
            .unwrap_or_default()
    );
    if let Some(b) = banner {
        text.push_str(&format!("{b}\n"));
    }
    let mut rows = Vec::new();
    for (i, s) in steps.iter().enumerate() {
        let state = states.get(&s.id);
        text.push_str(&format!(
            "{:>2} {}{}{}\n",
            i + 1,
            s.id,
            if s.optional { " (optional)" } else { "" },
            state.map(|(st, _)| format!("  {st}")).unwrap_or_default()
        ));
        rows.push(json!({
            "id": s.id, "name": s.name, "optional": s.optional,
            "state": state.map(|(st, _)| st), "duration_ms": state.map(|(_, d)| d),
        }));
    }
    ToolResult::ok(cap_with_marker(&text, 120, MAX_OUTPUT_BYTES)).with_data(json!({
        "engine": engine.id(),
        "run_id": run.map(|(_, id)| id),
        "steps": rows,
    }))
}

// ---- read_step_log ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadStepLogInput {
    step: String,
    run_id: Option<String>,
    lines: Option<usize>,
    start_line: Option<usize>,
    file: Option<String>,
}

pub(super) fn read_step_log(ws: &Workspace, input: &Value) -> ToolResult {
    let args: ReadStepLogInput = match parse_input("read_step_log", input) {
        Ok(a) => a,
        Err(e) => return e,
    };
    let lines = args.lines.unwrap_or(DEFAULT_LOG_LINES);
    if !(1..=MAX_LOG_LINES).contains(&lines) || args.start_line == Some(0) {
        return ToolResult::error(format!(
            "invalid input for 'read_step_log': lines must be 1 to {MAX_LOG_LINES}, start_line at least 1"
        ));
    }
    let (engine, _, steps) = match flow_context(ws) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let step_id = match resolve_step_id(&steps, &args.step) {
        Ok(id) => id,
        Err(e) => return ToolResult::error(format!("{e:#}. `list_flow_steps` shows the steps.")),
    };
    let (run_dir, run_id) = match locate_run(ws, "flow", args.run_id.as_deref()) {
        Ok(x) => x,
        Err(e) => return e,
    };
    // Every candidate is re-checked against the project root before it is opened.
    let files: Vec<_> = explain::step_log_files(&run_dir, &step_id)
        .into_iter()
        .filter(|p| resolve_within_root(ws.project.root(), &rel(ws, p)).is_ok())
        .collect();
    let name_of = |p: &std::path::Path| {
        p.strip_prefix(&run_dir)
            .map(|r| r.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| rel(ws, p))
    };
    let Some(file) = (match &args.file {
        Some(want) => files.iter().find(|p| name_of(p).ends_with(want.as_str())),
        None => files.first(),
    }) else {
        let listing = files
            .iter()
            .map(|p| name_of(p))
            .collect::<Vec<_>>()
            .join(", ");
        return ToolResult::error(if files.is_empty() {
            format!(
                "run {run_id} has no log for step {step_id} (it may not have run: `list_flow_steps` shows the state of each step)"
            )
        } else {
            format!(
                "no log '{}' for step {step_id}; the logs are: {listing}",
                args.file.unwrap_or_default()
            )
        });
    };
    let bytes = match std::fs::metadata(file) {
        Ok(m) if m.len() > MAX_LOG_READ => {
            return ToolResult::error(format!(
                "the log is {} MB, too large to read",
                m.len() >> 20
            ));
        }
        _ => std::fs::read(file),
    };
    let text = match bytes {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) => return ToolResult::error(format!("cannot read the log: {e}")),
    };
    let total = text.lines().count();
    let budget = MAX_OUTPUT_BYTES - 4_000;
    let shown = match args.start_line {
        Some(s) => {
            let part: Vec<&str> = text.lines().skip(s - 1).take(lines).collect();
            let end = s - 1 + part.len();
            let mut out = cap_with_marker(&part.join("\n"), lines, budget);
            if end < total {
                out.push_str(&format!("\n[{} more lines after line {end}]", total - end));
            }
            out
        }
        None => tail_lines(&text, lines, budget),
    };
    let known = explain::explain_for(engine, &text);
    let mut content = format!(
        "{} of run {run_id}: {} ({total} lines)\n",
        step_id,
        name_of(file)
    );
    if files.len() > 1 {
        content.push_str(&format!(
            "other logs of this step: {}\n",
            files
                .iter()
                .skip(1)
                .map(|p| name_of(p))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    content.push_str(&shown);
    if !known.is_empty() {
        content.push_str("\n\n");
        content.push_str(&explain::render(&known));
    }
    ToolResult::ok(content).with_data(json!({
        "step": step_id, "run_id": run_id, "file": rel(ws, file), "lines": total,
        "known_causes": known,
    }))
}

// ---- compare_runs ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompareInput {
    a: String,
    b: String,
}

pub(super) fn compare_runs(ws: &Workspace, input: &Value) -> ToolResult {
    let args: CompareInput = match parse_input("compare_runs", input) {
        Ok(a) => a,
        Err(e) => return e,
    };
    for r in [&args.a, &args.b] {
        if r.len() > 100 || r.chars().any(char::is_control) {
            return ToolResult::error(
                "invalid input for 'compare_runs': a run reference is at most 100 printable characters",
            );
        }
    }
    let index = RunIndex::scan(&ws.project.runs_dir());
    let (a, b) = match (index.resolve(&args.a), index.resolve(&args.b)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(e), _) | (_, Err(e)) => return ToolResult::error(format!("{e:#}")),
    };
    let d = history::diff(a, b);
    let mut text = format!(
        "a: {}  {:?}  {}\nb: {}  {:?}  {}\n{} improved, {} regressed\n",
        d.a.id,
        d.a.status,
        clip_line(&d.a.summary, 120),
        d.b.id,
        d.b.status,
        clip_line(&d.b.summary, 120),
        d.improved(),
        d.regressed()
    );
    let show = |v: &Option<Value>| {
        v.as_ref()
            .map_or("-".to_string(), |v| clip_line(&v.to_string(), 40))
    };
    for m in d
        .metrics
        .iter()
        .filter(|m| !matches!(m.judgement, history::Judgement::Unchanged))
    {
        text.push_str(&format!(
            "{:<34} {:>14} -> {:<14} {}{:?}\n",
            m.key,
            show(&m.a),
            show(&m.b),
            m.pct.map(|p| format!("({p:+.1}%) ")).unwrap_or_default(),
            m.judgement
        ));
    }
    for t in &d.tool_versions {
        text.push_str(&format!(
            "tool {}: {} -> {}\n",
            t.tool,
            t.a.as_deref().unwrap_or("-"),
            t.b.as_deref().unwrap_or("-")
        ));
    }
    if !d.configs.is_empty() {
        text.push_str(&format!(
            "{} config file(s) differ; see data.configs\n",
            d.configs.len()
        ));
    }
    let data = serde_json::to_value(&d).unwrap_or(Value::Null);
    ToolResult::ok(cap_with_marker(&text, 120, MAX_OUTPUT_BYTES)).with_data(data)
}

// ---- run_flow ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RunFlowInput {
    from: Option<String>,
    to: Option<String>,
    #[serde(default)]
    skip: Vec<String>,
}

fn explain_result(ws: &Workspace, engine: EngineKind, r: &FlowResult) -> Vec<Explanation> {
    let Some(step) = r.failed_step() else {
        return Vec::new();
    };
    let mut text = String::new();
    for d in r
        .diagnostics
        .iter()
        .filter(|d| d.severity == indie_tools::Severity::Error)
    {
        text.push_str(&d.message);
        text.push('\n');
    }
    for f in explain::step_log_files(&r.run_dir, &step.id) {
        if resolve_within_root(ws.project.root(), &rel(ws, &f)).is_ok()
            && std::fs::metadata(&f).is_ok_and(|m| m.len() <= MAX_LOG_READ)
            && let Ok(s) = std::fs::read_to_string(&f)
        {
            text.push_str(&s);
        }
    }
    explain::explain_for(engine, &text)
}

fn flow_summary(
    ws: &Workspace,
    r: &FlowResult,
    banner: Option<&str>,
    known: &[Explanation],
    timed_out: bool,
) -> String {
    let run_id = r
        .run_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let state = if timed_out {
        "STOPPED (time limit)"
    } else if r.cancelled {
        "CANCELLED"
    } else if r.ok {
        "ok"
    } else {
        "FAILED"
    };
    let mut s = format!(
        "flow {state}: {} ({:.0} s, run {run_id}, {})\n",
        clip_line(&r.summary, 200),
        r.duration_ms as f64 / 1000.0,
        rel(ws, &r.run_dir)
    );
    if let Some(b) = banner {
        s.push_str(&format!("{b}\n"));
    }
    let bad: Vec<String> = r
        .steps
        .iter()
        .filter(|x| {
            matches!(
                x.state,
                indie_flow::StepState::Fail | indie_flow::StepState::Warn
            )
        })
        .map(|x| format!("{} {:?}", x.id, x.state).to_lowercase())
        .collect();
    let done = r.steps.iter().filter(|x| x.state.succeeded()).count();
    s.push_str(&format!(
        "steps: {done} of {} finished ok or with warnings",
        r.steps.len()
    ));
    if !bad.is_empty() {
        s.push_str(&format!("; attention: {}", bad.join(", ")));
    }
    s.push('\n');
    let m = &r.metrics;
    s.push_str(&format!(
        "metrics: setup slack {}, hold slack {}, area {}, utilisation {}, router DRC {}\n",
        fmt_opt(m.wns_ns, " ns"),
        fmt_opt(m.whs_ns, " ns"),
        fmt_opt(m.area_um2, " um2"),
        fmt_opt(m.util_pct, " %"),
        m.drc_count.map_or("-".into(), |d| d.to_string()),
    ));
    if let Some(step) = r.failed_step() {
        s.push_str(&format!(
            "failed step: {} (read it with read_step_log)\n",
            step.id
        ));
        if let Some(d) = r
            .diagnostics
            .iter()
            .find(|d| d.severity == indie_tools::Severity::Error)
        {
            s.push_str(&format!("error: {}\n", clip_line(&d.message, 400)));
        }
    }
    if !known.is_empty() {
        s.push('\n');
        s.push_str(&explain::render(known));
    }
    s
}

pub(super) fn run_flow(
    ws: &Workspace,
    st: &FlowState,
    input: &Value,
    cancel: &CancelToken,
) -> ToolResult {
    let args: RunFlowInput = match parse_input("run_flow", input) {
        Ok(a) => a,
        Err(e) => return e,
    };
    if args.skip.len() > 20 {
        return ToolResult::error("invalid input for 'run_flow': at most 20 skipped steps");
    }
    let max = ws
        .project
        .manifest
        .agent
        .as_ref()
        .and_then(|a| a.flow_max_runs)
        .unwrap_or(DEFAULT_FLOW_RUNS);
    if !take(&st.flow_runs, max) {
        return ToolResult::error(format!(
            "run_flow budget used up: at most {max} flow runs per session ([agent] flow_max_runs in indie.toml). Work from the runs you have: read_step_log, compare_runs."
        ));
    }
    let range = StepRange {
        from: args.from,
        to: args.to,
        skip: args.skip,
        resume_from: None,
    };
    one_run(ws, st, &Map::new(), &range, cancel).map_or_else(
        ToolResult::error,
        |(res, text, data)| {
            let _ = res;
            ToolResult::ok(text).with_data(data)
        },
    )
}

/// One budgeted run. `Ok((result, text, data))` for every flow outcome that is a result (also a
/// failed design); `Err(message)` when it could not run, or was cancelled.
fn one_run(
    ws: &Workspace,
    st: &FlowState,
    overrides: &Map<String, Value>,
    range: &StepRange,
    cancel: &CancelToken,
) -> Result<(FlowResult, String, Value), String> {
    let (engine, banner, _) = flow_context(ws).map_err(|e| e.content)?;
    let (outcome, timed_out) = with_deadline(cancel, timeout_s(ws), |token| {
        let setup = (st.factory)(&ws.project, overrides, token)?;
        run_prepared(&ws.project, setup, range, &|_| {}, token)
    });
    let result = outcome.map_err(|e| format!("the flow could not run: {e:#}"))?;
    let known = explain_result(ws, engine, &result);
    let text = flow_summary(ws, &result, banner, &known, timed_out);
    if result.cancelled {
        return Err(if timed_out {
            format!(
                "the flow was stopped after the time limit ([agent] flow_timeout_s = {}). {text}",
                timeout_s(ws)
            )
        } else {
            format!("cancelled. {text}")
        });
    }
    let data = json!({
        "ok": result.ok,
        "run_id": result.run_dir.file_name().map(|n| n.to_string_lossy()),
        "run_dir": rel(ws, &result.run_dir),
        "failed_step": result.failed_step().map(|s| &s.id),
        "metrics": result.metrics.to_json(),
        "steps": result.steps,
        "known_causes": known,
    });
    Ok((result, text, data))
}

// ---- settings: validation shared by propose_config_change and explore_config ----

/// Checks one setting and returns it as JSON. `clock_period_ns` must be a positive number; every
/// other name is a variable of the project's engine with the right type.
fn check_setting(engine: EngineKind, name: &str, raw: &Value) -> Result<Value, String> {
    let value = match raw {
        Value::String(s) => variables::parse_value(s),
        other => other.clone(),
    };
    if name == CLOCK_PERIOD_KEY {
        return match value.as_f64() {
            Some(ns) if ns > 0.0 && ns <= 100_000.0 => Ok(json!(ns)),
            _ => Err(format!(
                "{name} must be a number of nanoseconds above 0, got {raw}"
            )),
        };
    }
    if let Some((_, key)) = DERIVED.iter().find(|(d, _)| *d == name) {
        return Err(format!(
            "{name} is derived from indie.toml; change {key} instead"
        ));
    }
    if name.is_empty()
        || name.len() > 64
        || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(format!(
            "'{name}' is not a variable name (letters, digits and _)"
        ));
    }
    let mut one = Map::new();
    one.insert(name.to_string(), value.clone());
    if let Some(issue) = variables::variables(engine).check(&one).into_iter().next() {
        let level = if issue.level == Level::Error {
            "wrong value"
        } else {
            "not accepted"
        };
        return Err(format!("{name}: {level}: {}", issue.message));
    }
    Ok(value)
}

// ---- propose_config_change ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    variable: String,
    value: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProposeConfigInput {
    changes: Vec<Change>,
    rationale: String,
}

/// Sets `[table] key = value` in an indie.toml text, keeping comments and formatting.
fn set_toml_key(text: &str, table: &str, key: &str, value: &Value) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("indie.toml: {e}"))?;
    let t = doc
        .entry(table)
        .or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()))
        .as_table_like_mut()
        .ok_or_else(|| format!("[{table}] in indie.toml is not a table"))?;
    let v: toml_edit::Value = match value {
        Value::Number(n) if n.is_i64() => n.as_i64().unwrap_or_default().into(),
        Value::Number(n) => n.as_f64().unwrap_or_default().into(),
        Value::String(s) => s.as_str().into(),
        _ => return Err(format!("{key} needs a number or a name")),
    };
    match t.get_mut(key) {
        Some(item) => {
            let mut new = v;
            if let Some(old) = item.as_value() {
                *new.decor_mut() = old.decor().clone();
            }
            *item = toml_edit::Item::Value(new);
        }
        None => {
            t.insert(key, toml_edit::Item::Value(v));
        }
    }
    Ok(doc.to_string())
}

fn is_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_$[]".contains(c))
}

pub(super) fn propose_config_change(ws: &Workspace, input: &Value) -> ToolResult {
    let args: ProposeConfigInput = match parse_input("propose_config_change", input) {
        Ok(a) => a,
        Err(e) => return e,
    };
    if args.rationale.trim().is_empty() {
        return ToolResult::error("rationale must say why the change is needed");
    }
    if args.changes.is_empty() || args.changes.len() > MAX_CHANGES {
        return ToolResult::error(format!(
            "invalid input for 'propose_config_change': 1 to {MAX_CHANGES} changes"
        ));
    }
    let (engine, _, _) = match flow_context(ws) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let root = ws.project.root();
    let path = match resolve_within_root(root, "indie.toml") {
        Ok(p) => p,
        Err(e) => return ToolResult::error(format!("refused: {e}")),
    };
    let mut text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => return ToolResult::error(format!("cannot read indie.toml: {e}")),
    };
    let mut flow_vars = Map::new();
    let mut changed = Vec::new();
    for c in &args.changes {
        let name = c.variable.as_str();
        match name {
            "clock_port" | "top" => {
                if !is_name(c.value.trim()) {
                    return ToolResult::error(format!("{name}: '{}' is not a valid name", c.value));
                }
                let table = if name == "top" {
                    "project"
                } else {
                    "constraints"
                };
                match set_toml_key(
                    &text,
                    table,
                    name,
                    &Value::String(c.value.trim().to_string()),
                ) {
                    Ok(t) => text = t,
                    Err(e) => return ToolResult::error(e),
                }
            }
            CLOCK_PERIOD_KEY => {
                match check_setting(engine, name, &Value::String(c.value.clone())) {
                    Ok(v) => match set_toml_key(&text, "constraints", name, &v) {
                        Ok(t) => text = t,
                        Err(e) => return ToolResult::error(e),
                    },
                    Err(e) => return ToolResult::error(format!("refused: {e}")),
                }
            }
            _ => match check_setting(engine, name, &Value::String(c.value.clone())) {
                Ok(v) => {
                    flow_vars.insert(name.to_string(), v);
                    changed.push(name.to_string());
                }
                Err(e) => return ToolResult::error(format!("refused: {e}")),
            },
        }
    }
    if !flow_vars.is_empty() {
        match variables::edit_config(&text, &flow_vars, &[]) {
            Ok(t) => text = t,
            Err(e) => return ToolResult::error(format!("{e:#}")),
        }
    }
    if let Err(e) = variables::validate_manifest(&text) {
        return ToolResult::error(format!("the change would make indie.toml invalid: {e:#}"));
    }
    let edit = match make_edit(root, "indie.toml", &text, &args.rationale) {
        Ok(e) => e,
        Err(e) => return ToolResult::error(e.to_string()),
    };
    let rerun = variables::variables(engine)
        .invalidation(&changed)
        .map(|i| {
            format!(
                "\nAfter approval, `run_flow` with from = '{}' reruns {} of {} steps.",
                i.from, i.rerun, i.total
            )
        })
        .unwrap_or_default();
    let diff = cap_with_marker(&edit.unified_diff, 60, MAX_OUTPUT_BYTES);
    let content = format!(
        "Proposed change to indie.toml. Nothing was written: it takes effect only if the user approves it.{rerun}\n\n{diff}"
    );
    match serde_json::to_value(&edit) {
        Ok(data) => ToolResult::ok(content).with_data(data),
        Err(e) => ToolResult::error(format!("cannot encode the proposal: {e}")),
    }
}

// ---- explore_config ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExploreInput {
    variants: Vec<Map<String, Value>>,
    from: Option<String>,
    to: Option<String>,
}

pub(super) fn explore_config(
    ws: &Workspace,
    st: &FlowState,
    input: &Value,
    cancel: &CancelToken,
) -> ToolResult {
    let args: ExploreInput = match parse_input("explore_config", input) {
        Ok(a) => a,
        Err(e) => return e,
    };
    let max = ws
        .project
        .manifest
        .agent
        .as_ref()
        .and_then(|a| a.explore_max_runs)
        .unwrap_or(0);
    if max == 0 {
        return ToolResult::error(
            "explore_config is disabled. The user can enable it by setting explore_max_runs = <N> under [agent] in indie.toml (N = the most flow runs it may start per session). Use run_flow for single runs.",
        );
    }
    if args.variants.is_empty() || args.variants.len() > MAX_VARIANTS {
        return ToolResult::error(format!(
            "invalid input for 'explore_config': 1 to {MAX_VARIANTS} variants"
        ));
    }
    let (engine, banner, _) = match flow_context(ws) {
        Ok(c) => c,
        Err(e) => return e,
    };
    // Validate every variant before the first run starts.
    let mut variants = Vec::new();
    for (i, v) in args.variants.iter().enumerate() {
        if v.is_empty() || v.len() > MAX_VARS_PER_VARIANT {
            return ToolResult::error(format!(
                "variant {}: 1 to {MAX_VARS_PER_VARIANT} settings",
                i + 1
            ));
        }
        let mut o = Map::new();
        for (k, raw) in v {
            match check_setting(engine, k, raw) {
                Ok(val) => {
                    o.insert(k.clone(), val);
                }
                Err(e) => return ToolResult::error(format!("variant {}: {e}", i + 1)),
            }
        }
        variants.push(o);
    }
    let range = StepRange {
        from: args.from,
        to: args.to,
        skip: Vec::new(),
        resume_from: None,
    };
    let mut rows: Vec<Value> = Vec::new();
    let mut table: Vec<(bool, Option<f64>, Option<f64>, String)> = Vec::new();
    let mut not_run = Vec::new();
    for (i, o) in variants.iter().enumerate() {
        let label = serde_json::to_string(o).unwrap_or_default();
        if cancel.is_cancelled() {
            not_run.push(format!("variant {} {label}: cancelled", i + 1));
            continue;
        }
        if !take(&st.explore_runs, max) {
            not_run.push(format!(
                "variant {} {label}: not run, budget of {max} run(s) used up",
                i + 1
            ));
            continue;
        }
        match one_run(ws, st, o, &range, cancel) {
            Ok((r, _, _)) => {
                let m = &r.metrics;
                let line = format!(
                    "{} | {} | setup slack {} | area {} | util {} | {:.0} s | run {}",
                    label,
                    if r.ok { "ok" } else { "FAILED" },
                    fmt_opt(m.wns_ns, " ns"),
                    fmt_opt(m.area_um2, " um2"),
                    fmt_opt(m.util_pct, " %"),
                    r.duration_ms as f64 / 1000.0,
                    r.run_dir
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                );
                rows.push(json!({
                    "settings": o, "ok": r.ok, "wns_ns": m.wns_ns, "area_um2": m.area_um2,
                    "util_pct": m.util_pct, "run_dir": rel(ws, &r.run_dir),
                }));
                table.push((r.ok, m.wns_ns, m.area_um2, line));
            }
            Err(e) => not_run.push(format!("variant {} {label}: {}", i + 1, clip_line(&e, 200))),
        }
    }
    // Passed first, then the best (highest) setup slack, then the smallest area.
    let order = |a: &(bool, Option<f64>, Option<f64>, String),
                 b: &(bool, Option<f64>, Option<f64>, String)| {
        b.0.cmp(&a.0)
            .then(
                b.1.unwrap_or(f64::NEG_INFINITY)
                    .total_cmp(&a.1.unwrap_or(f64::NEG_INFINITY)),
            )
            .then(
                a.2.unwrap_or(f64::INFINITY)
                    .total_cmp(&b.2.unwrap_or(f64::INFINITY)),
            )
    };
    let mut idx: Vec<usize> = (0..table.len()).collect();
    idx.sort_by(|&a, &b| order(&table[a], &table[b]));
    let mut text = format!(
        "{} variant(s) run, ranked (passed first, then best setup slack, then smallest area). indie.toml was not changed.\n",
        table.len()
    );
    if let Some(b) = banner {
        text.push_str(&format!("{b}\n"));
    }
    for (rank, &i) in idx.iter().enumerate() {
        text.push_str(&format!("{}. {}\n", rank + 1, table[i].3));
    }
    for n in &not_run {
        text.push_str(&format!("- {n}\n"));
    }
    let used = st.explore_runs.load(Ordering::SeqCst);
    text.push_str(&format!(
        "explore budget used: {used} of {max}. To adopt a variant, call propose_config_change.\n"
    ));
    let ranked: Vec<Value> = idx.iter().map(|&i| rows[i].clone()).collect();
    ToolResult::ok(cap_with_marker(&text, 80, MAX_OUTPUT_BYTES)).with_data(json!({
        "ranked": ranked, "not_run": not_run, "budget": {"used": used, "max": max},
    }))
}
