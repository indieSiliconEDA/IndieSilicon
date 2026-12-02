//! The basic operation tools: `project_info`, `lint`, `simulate`, `synthesize`, `read_run`,
//! plus helpers shared with the later tools (`locate_run`, `format_run`, ...).

use std::path::{Path, PathBuf};

use indie_toolhost::paths::{resolve_within_root, validate_identifier};
use indie_toolhost::{CancelToken, ToolResult};
use serde::Deserialize;
use serde_json::{Value, json};

use super::util::{
    MAX_DIAGNOSTICS, MAX_OUTPUT_BYTES, cap_with_marker, clip_line, parse_input, read_tail,
    tail_lines, truncation_marker,
};
use crate::run::RunRecord;
use crate::sim::SimOptions;
use crate::{EventSink, Workspace};

/// Tools whose backend `project_info` reports.
const PROBED_TOOLS: &[&str] = &["iverilog", "vvp", "verilator", "yosys", "sby", "eqy"];
const MAX_LISTED_SOURCES: usize = 100;
/// Tail of a run's `log.txt` appended to operation results.
const OP_LOG_LINES: usize = 40;
const OP_LOG_BYTES: usize = 4_000;
const READ_RUN_LOG_LINES: usize = 80;
const READ_RUN_LOG_BYTES: usize = 8_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NoInput {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SimInput {
    coverage: Option<bool>,
}

pub(super) fn project_info(ws: &Workspace, input: &Value) -> ToolResult {
    if let Err(e) = parse_input::<NoInput>("project_info", input) {
        return e;
    }
    let project = &ws.project;
    let m = &project.manifest;
    let display = |files: Result<Vec<std::path::PathBuf>, indie_project::ProjectError>| match files
    {
        Ok(f) => f
            .iter()
            .map(|p| project.display_path(p).into_owned())
            .collect::<Vec<_>>(),
        Err(_) => Vec::new(),
    };
    let rtl = display(project.rtl_files());
    let testbench = display(project.testbench_files());

    let mut backends = serde_json::Map::new();
    let mut backend_lines = Vec::new();
    for tool in PROBED_TOOLS {
        let pref = serde_json::to_value(ws.toolchain.preference(tool)).unwrap_or(Value::Null);
        let (entry, line) = match ws.toolchain.resolve(tool) {
            Ok(r) => {
                let label = r.backend.label();
                (
                    json!({"preference": pref, "found": true, "backend": label, "program": r.program}),
                    format!("  {tool}: {label} ({})", r.program),
                )
            }
            Err(_) => (
                json!({"preference": pref, "found": false}),
                format!("  {tool}: not found (preference {pref})"),
            ),
        };
        backends.insert((*tool).to_string(), entry);
        backend_lines.push(line);
    }

    let simulator = m.sim.as_ref().map(|s| {
        json!({
            "simulator": serde_json::to_value(s.simulator).unwrap_or(Value::Null),
            "top": s.top,
            "testbench": s.testbench,
            "timeout_s": s.timeout_s,
        })
    });
    let lint_tool = serde_json::to_value(m.lint.tool).unwrap_or(Value::Null);

    let mut text = format!(
        "project: {} (top module: {})\n",
        project.name(),
        m.project.top
    );
    match &m.sim {
        Some(s) => text.push_str(&format!(
            "simulation: {} (testbench top: {}, timeout {} s)\n",
            serde_json::to_value(s.simulator)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default(),
            s.top,
            s.timeout_s
        )),
        None => text.push_str("simulation: not configured (no [sim] section in indie.toml)\n"),
    }
    text.push_str(&format!("lint tool: {lint_tool}\n"));
    text.push_str(&format!(
        "checks: tests {} (run_tests), formal {} (run_formal), equivalence {} (check_equivalence)\n",
        if m.test.is_some() {
            "configured"
        } else {
            "not configured (no [test] in indie.toml)"
        },
        if m.formal.is_some() {
            "configured"
        } else {
            "defaults (no [formal])"
        },
        if m.equiv.is_some() {
            "configured"
        } else {
            "defaults (no [equiv])"
        },
    ));
    text.push_str(&format!(
        "rtl globs: {}\n",
        serde_json::to_string(&m.sources.rtl).unwrap_or_default()
    ));
    text.push_str(&file_list("rtl files", &rtl));
    text.push_str(&file_list("testbench files", &testbench));
    if !m.sources.include_dirs.is_empty() {
        text.push_str(&format!(
            "include dirs: {}\n",
            m.sources.include_dirs.join(", ")
        ));
    }
    if !m.sources.defines.is_empty() {
        let defs: Vec<String> = m
            .sources
            .defines
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        text.push_str(&format!("defines: {}\n", defs.join(", ")));
    }
    text.push_str("tools:\n");
    text.push_str(&backend_lines.join("\n"));

    let data = json!({
        "name": project.name(),
        "top": m.project.top,
        "schema": m.project.schema,
        "sim": simulator,
        "lint_tool": lint_tool,
        "checks": {
            "test_configured": m.test.is_some(),
            "formal_configured": m.formal.is_some(),
            "equiv_configured": m.equiv.is_some(),
        },
        "sources": {
            "rtl_globs": m.sources.rtl,
            "rtl_files": rtl,
            "testbench_files": testbench,
            "include_dirs": m.sources.include_dirs,
            "defines": m.sources.defines,
        },
        "backends": backends,
    });
    ToolResult::ok(text).with_data(data)
}

fn file_list(label: &str, files: &[String]) -> String {
    if files.is_empty() {
        return format!("{label}: none\n");
    }
    let mut s = format!("{label} ({}):\n", files.len());
    for f in files.iter().take(MAX_LISTED_SOURCES) {
        s.push_str(&format!("  {f}\n"));
    }
    if files.len() > MAX_LISTED_SOURCES {
        s.push_str(&format!(
            "  {}\n",
            truncation_marker(files.len() - MAX_LISTED_SOURCES)
        ));
    }
    s
}

/// Which operation to run.
#[derive(Clone, Copy)]
pub(super) enum Op {
    Lint,
    Sim,
    Synth,
}

impl Op {
    fn tool(self) -> &'static str {
        match self {
            Op::Lint => "lint",
            Op::Sim => "simulate",
            Op::Synth => "synthesize",
        }
    }
}

/// Runs a `Workspace` operation with the caller's cancel token and reports it.
pub(super) fn run_op(ws: &Workspace, op: Op, input: &Value, cancel: &CancelToken) -> ToolResult {
    let mut coverage = None;
    if matches!(op, Op::Sim) {
        match parse_input::<SimInput>(op.tool(), input) {
            Ok(a) => coverage = a.coverage,
            Err(e) => return e,
        }
    } else if let Err(e) = parse_input::<NoInput>(op.tool(), input) {
        return e;
    }
    let sink: EventSink<'_> = &|_| {};
    let result = match op {
        Op::Lint => ws.lint(cancel.clone(), sink),
        Op::Sim => ws.sim_with(SimOptions { coverage }, cancel.clone(), sink),
        Op::Synth => ws.synth(cancel.clone(), sink),
    };
    let record: RunRecord = match result {
        Ok(r) => r,
        Err(e) => return ToolResult::error(format!("{} could not run: {e:#}", op.tool())),
    };
    // Simulation output is what the agent debugs from; for the others the tail is only
    // worth showing when the run failed without explaining itself.
    let tail = match op {
        Op::Sim => true,
        _ => !record.ok && record.diagnostics.is_empty(),
    };
    finish_run(ws, &record, cancel, tail.then_some(OP_TAIL), false)
}

/// Log lines and bytes appended to an operation result when the log explains the outcome.
pub(super) const OP_TAIL: (usize, usize) = (OP_LOG_LINES, OP_LOG_BYTES);

/// Turns a finished run into a tool result: text for the model, the full record as `data`.
/// A design that fails its checks is a normal result the agent works from; only an
/// interrupted run (or one the caller marks as an environment problem) is a tool error.
pub(super) fn finish_run(
    ws: &Workspace,
    record: &RunRecord,
    cancel: &CancelToken,
    log_tail: Option<(usize, usize)>,
    environment_problem: bool,
) -> ToolResult {
    let value = serde_json::to_value(record).unwrap_or(Value::Null);
    let mut content = format_run(ws, &value, log_tail);
    if let Some(pct) = value["metrics"]["coverage"]["total_pct"].as_f64() {
        content.push_str(&format!(
            "\ncoverage: {pct:.1}% of instrumented lines (use `read_coverage` for per-file numbers and uncovered lines)"
        ));
    }
    let cancelled = cancel.is_cancelled() || record.commands.iter().any(|c| c.cancelled);
    let result = if cancelled {
        ToolResult::error(format!("cancelled\n{content}"))
    } else if environment_problem {
        ToolResult::error(content)
    } else {
        ToolResult::ok(content)
    };
    result.with_data(value)
}

/// Text for a run record (as serialized `RunRecord` / `run.json`).
pub(super) fn format_run(ws: &Workspace, run: &Value, log_tail: Option<(usize, usize)>) -> String {
    let get = |k: &str| run.get(k).and_then(Value::as_str).unwrap_or("");
    let ok = run.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let run_dir = get("run_dir");
    let rel_dir = display_path(ws, run_dir);
    let mut out = format!(
        "{}: {} [{}]\nrun: {rel_dir}\n",
        get("op"),
        get("summary"),
        if ok { "ok" } else { "FAILED" }
    );
    if let Some(ms) = run.get("duration_ms").and_then(Value::as_u64) {
        out.push_str(&format!("duration: {ms} ms\n"));
    }
    if let Some(cmds) = run.get("commands").and_then(Value::as_array) {
        for c in cmds {
            out.push_str(&format!(
                "command: {} on {} -> exit {}{}\n",
                c["tool"].as_str().unwrap_or("?"),
                c["backend"].as_str().unwrap_or("?"),
                c["exit_code"]
                    .as_i64()
                    .map_or("none".to_string(), |c| c.to_string()),
                if c["timed_out"].as_bool() == Some(true) {
                    " (timed out)"
                } else if c["cancelled"].as_bool() == Some(true) {
                    " (cancelled)"
                } else {
                    ""
                }
            ));
        }
    }
    let block = super::checks::format_metrics(ws, run);
    if let Some(block) = &block {
        out.push_str(block);
    } else if let Some(metrics) = run
        .get("metrics")
        .filter(|m| m.as_object().is_some_and(|o| !o.is_empty()))
    {
        out.push_str(&format!(
            "metrics: {}\n",
            clip_line(&metrics.to_string(), 1500)
        ));
    }
    out.push_str(&format_diagnostics(ws, run, block.is_some()));
    if let Some((lines, bytes)) = log_tail
        && let Some(log) = read_tail(&Path::new(run_dir).join("log.txt"), (bytes * 2) as u64)
    {
        out.push_str("--- end of log ---\n");
        // Keep paths short and free of the user's directory layout.
        let log = log.replace(
            &ws.project.root().to_string_lossy().into_owned(),
            "<project>",
        );
        out.push_str(&tail_lines(&log, lines, bytes));
        out.push('\n');
    }
    cap_with_marker(out.trim_end(), usize::MAX, MAX_OUTPUT_BYTES * 2)
}

/// The diagnostics section. With `hide_covered`, diagnostics the check-specific block already
/// reports (see `checks::is_covered_diagnostic`) are left out, and the section vanishes if
/// nothing else remains.
pub(super) fn format_diagnostics(ws: &Workspace, run: &Value, hide_covered: bool) -> String {
    let all: Vec<&Value> = run
        .get("diagnostics")
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    let diags: Vec<&Value> = all
        .iter()
        .copied()
        .filter(|d| !(hide_covered && super::checks::is_covered_diagnostic(run, d)))
        .collect();
    if diags.is_empty() {
        return if all.is_empty() {
            "diagnostics: none\n".to_string()
        } else {
            String::new()
        };
    }
    let rank = |d: &Value| match d["severity"].as_str() {
        Some("error") => 0,
        Some("warning") => 1,
        _ => 2,
    };
    let count = |s: &str| diags.iter().filter(|d| d["severity"] == s).count();
    let mut sorted = diags.clone();
    sorted.sort_by_key(|d| rank(d)); // stable: keeps tool order within a severity
    let mut out = format!(
        "diagnostics: {} error(s), {} warning(s), {} total\n",
        count("error"),
        count("warning"),
        diags.len()
    );
    for d in sorted.iter().take(MAX_DIAGNOSTICS) {
        let mut loc = d["file"]
            .as_str()
            .map(|f| display_path(ws, f))
            .unwrap_or_default();
        if let Some(line) = d["line"].as_u64() {
            loc.push_str(&format!(":{line}"));
            if let Some(col) = d["column"].as_u64() {
                loc.push_str(&format!(":{col}"));
            }
        }
        let code = d["code"]
            .as_str()
            .map(|c| format!(" [{c}]"))
            .unwrap_or_default();
        out.push_str(&format!(
            "  {}({}): {}{}{code}\n",
            d["severity"].as_str().unwrap_or("note"),
            d["tool"].as_str().unwrap_or("?"),
            if loc.is_empty() {
                String::new()
            } else {
                format!("{loc}: ")
            },
            clip_line(d["message"].as_str().unwrap_or(""), 500),
        ));
    }
    if diags.len() > MAX_DIAGNOSTICS {
        out.push_str(&format!(
            "  {}\n",
            truncation_marker(diags.len() - MAX_DIAGNOSTICS)
        ));
    }
    out
}

/// Project-relative display form of a recorded host path.
pub(super) fn display_path(ws: &Workspace, path: &str) -> String {
    ws.project.display_path(Path::new(path)).into_owned()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadRunInput {
    op: String,
    run_id: Option<String>,
}

/// Finds the directory of one recorded run: `runs/<op>/<run_id>`, or the latest run of `op`.
/// Returns the directory and the run id, or an error result that says what is available.
pub(super) fn locate_run(
    ws: &Workspace,
    op: &str,
    run_id: Option<&str>,
) -> Result<(PathBuf, String), ToolResult> {
    validate_identifier("op", op).map_err(ToolResult::error)?;
    if let Some(id) = run_id {
        validate_identifier("run_id", id).map_err(ToolResult::error)?;
    }
    let root = ws.project.root();
    let op_rel = format!("runs/{op}");
    let op_dir = resolve_within_root(root, &op_rel)
        .map_err(|e| ToolResult::error(format!("refused: {e}")))?;
    let ids = run_ids(&op_dir);
    if ids.is_empty() {
        return Err(ToolResult::error(format!(
            "no '{op}' runs recorded yet; run the matching tool first"
        )));
    }
    let id = match run_id {
        Some(id) if ids.iter().any(|i| i == id) => id.to_string(),
        Some(id) => {
            let recent: Vec<_> = ids.iter().rev().take(5).cloned().collect();
            return Err(ToolResult::error(format!(
                "no '{op}' run with id '{id}'. Most recent ids: {}",
                recent.join(", ")
            )));
        }
        None => std::fs::read_to_string(op_dir.join("latest"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| ids.contains(s))
            .or_else(|| ids.last().cloned())
            .unwrap_or_default(),
    };
    Ok((op_dir.join(&id), id))
}

pub(super) fn read_run(ws: &Workspace, input: &Value) -> ToolResult {
    let args: ReadRunInput = match parse_input("read_run", input) {
        Ok(a) => a,
        Err(e) => return e,
    };
    let (dir, id) = match locate_run(ws, &args.op, args.run_id.as_deref()) {
        Ok(x) => x,
        Err(e) => return e,
    };
    let text = match std::fs::read_to_string(dir.join("run.json")) {
        Ok(t) => t,
        Err(e) => {
            return ToolResult::error(format!("cannot read runs/{}/{id}/run.json: {e}", args.op));
        }
    };
    let value: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            return ToolResult::error(format!(
                "runs/{}/{id}/run.json is not valid JSON: {e}",
                args.op
            ));
        }
    };
    // Use the directory we actually read, not whatever path the record was written with
    // (the project may have been moved since).
    let mut shown = value.clone();
    shown["run_dir"] = Value::String(dir.to_string_lossy().into_owned());
    let content = format_run(ws, &shown, Some((READ_RUN_LOG_LINES, READ_RUN_LOG_BYTES)));
    ToolResult::ok(format!("run id: {id}\n{content}")).with_data(value)
}

/// Run directory names under `runs/<op>/`, oldest first (names are timestamps).
pub(super) fn run_ids(op_dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(op_dir) else {
        return Vec::new();
    };
    let mut ids: Vec<String> = rd
        .flatten()
        .filter(|e| e.path().join("run.json").is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    ids.sort();
    ids
}
