//! The verification tools: `run_tests` (cocotb), `run_formal` (SymbiYosys) and
//! `check_equivalence` (EQY).
//!
//! Like `lint`/`simulate`/`synthesize`, a check that finds a problem in the design is a normal
//! result (`is_error: false`, `[FAILED]` in the text, `data.ok == false`). `is_error` means
//! the check could not run (missing tool, bad configuration) or was cancelled.

use std::collections::HashMap;
use std::sync::LazyLock;

use indie_project::FormalMode;
use indie_toolhost::{CancelToken, ToolResult};
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;

use super::ops::{NoInput, display_path, finish_run};
use super::util::{clip_line, parse_input, truncation_marker};
use crate::formal::FormalOptions;
use crate::test::TestRequest;
use crate::{EventSink, Workspace};

/// Most per-test / per-partition lines a result lists before it says how many more there are.
const MAX_LISTED: usize = 30;
/// Lines of a failure message shown per test.
const MESSAGE_LINES: usize = 4;
const MESSAGE_LINE_CHARS: usize = 300;
const MAX_NAMES: usize = 50;
const MAX_DEPTH: u32 = 10_000;

/// `FormalMode`s from the strings the model sends.
fn parse_modes(modes: &[String]) -> Result<Vec<FormalMode>, String> {
    let mut out = Vec::new();
    for m in modes {
        let mode = match m.as_str() {
            "bmc" => FormalMode::Bmc,
            "prove" => FormalMode::Prove,
            "cover" => FormalMode::Cover,
            other => {
                return Err(format!(
                    "unknown formal mode '{other}': use 'bmc', 'prove' or 'cover'"
                ));
            }
        };
        if !out.contains(&mode) {
            out.push(mode);
        }
    }
    Ok(out)
}

// ---- run_tests ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RunTestsInput {
    #[serde(default)]
    names: Vec<String>,
    seed: Option<u64>,
}

pub(super) fn run_tests(ws: &Workspace, input: &Value, cancel: &CancelToken) -> ToolResult {
    let args: RunTestsInput = match parse_input("run_tests", input) {
        Ok(a) => a,
        Err(e) => return e,
    };
    if args.names.len() > MAX_NAMES {
        return ToolResult::error(format!(
            "invalid input for 'run_tests': at most {MAX_NAMES} test names"
        ));
    }
    for n in &args.names {
        if n.is_empty() || n.len() > 200 || n.chars().any(char::is_control) {
            return ToolResult::error(
                "invalid input for 'run_tests': a test name must be 1 to 200 printable characters \
                 (for example 'counts_up_when_enabled' or 'test_counter.reset_clears_count')",
            );
        }
    }
    let req = TestRequest {
        names: args.names,
        seed: args.seed,
    };
    let sink: EventSink<'_> = &|_| {};
    let record = match ws.test(&req, cancel.clone(), sink) {
        Ok(r) => r,
        Err(e) => return ToolResult::error(format!("run_tests could not run: {e:#}")),
    };
    // cocotb missing from the Python interpreter is an environment problem the agent cannot
    // fix by editing the design, so it is a tool error rather than a failed test.
    let env_problem = !record.ok
        && record.metrics.get("tests").is_none()
        && record.summary.contains("cocotb is not installed");
    let tail = (!record.ok && record.metrics.get("tests").is_none()).then_some(super::ops::OP_TAIL);
    finish_run(ws, &record, cancel, tail, env_problem)
}

// ---- run_formal ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RunFormalInput {
    modes: Option<Vec<String>>,
    depth: Option<u32>,
    engine: Option<String>,
}

pub(super) fn run_formal(ws: &Workspace, input: &Value, cancel: &CancelToken) -> ToolResult {
    let args: RunFormalInput = match parse_input("run_formal", input) {
        Ok(a) => a,
        Err(e) => return e,
    };
    let modes = match &args.modes {
        Some(m) if m.is_empty() => {
            return ToolResult::error(
                "invalid input for 'run_formal': `modes` must list at least one of 'bmc', \
                 'prove', 'cover' (omit it to use [formal] mode from indie.toml)",
            );
        }
        Some(m) => match parse_modes(m) {
            Ok(m) => Some(m),
            Err(e) => return ToolResult::error(format!("invalid input for 'run_formal': {e}")),
        },
        None => None,
    };
    if let Some(d) = args.depth
        && !(1..=MAX_DEPTH).contains(&d)
    {
        return ToolResult::error(format!(
            "invalid input for 'run_formal': depth must be between 1 and {MAX_DEPTH}"
        ));
    }
    if let Some(e) = &args.engine
        && let Err(msg) = indie_tools::sby::validate_engine(e)
    {
        return ToolResult::error(format!("invalid input for 'run_formal': {msg}"));
    }
    let opts = FormalOptions {
        modes,
        depth: args.depth,
        engine: args.engine,
    };
    let sink: EventSink<'_> = &|_| {};
    let record = match ws.formal_with(&opts, cancel.clone(), sink) {
        Ok(r) => r,
        Err(e) => return ToolResult::error(format!("run_formal could not run: {e:#}")),
    };
    // A task that "did not run to a result" (syntax error in a property file, missing sby
    // solver) explains itself in the diagnostics; show the log tail only if it does not.
    let tail = (!record.ok && record.diagnostics.is_empty()).then_some(super::ops::OP_TAIL);
    finish_run(ws, &record, cancel, tail, false)
}

// ---- check_equivalence ----

pub(super) fn check_equivalence(ws: &Workspace, input: &Value, cancel: &CancelToken) -> ToolResult {
    if let Err(e) = parse_input::<NoInput>("check_equivalence", input) {
        return e;
    }
    let sink: EventSink<'_> = &|_| {};
    let record = match ws.equiv(cancel.clone(), sink) {
        Ok(r) => r,
        Err(e) => return ToolResult::error(format!("check_equivalence could not run: {e:#}")),
    };
    let tail = (!record.ok && record.diagnostics.is_empty()).then_some(super::ops::OP_TAIL);
    finish_run(ws, &record, cancel, tail, false)
}

// ---- output shaping (pure functions over the serialized run record) ----

/// The check-specific part of a run record's text, replacing the generic `metrics:` line.
/// `None` for other operations and for records without the metrics that block needs.
pub(super) fn format_metrics(ws: &Workspace, run: &Value) -> Option<String> {
    match run["op"].as_str()? {
        "test" => format_test_metrics(ws, run),
        "formal" => format_formal_metrics(ws, run),
        "equiv" => format_equiv_metrics(ws, run),
        _ => None,
    }
}

/// Diagnostics a check block already says, so the generic diagnostics list leaves them out:
/// for a test run, the one-per-failed-test diagnostics (their `code` is `module.name`).
pub(super) fn is_covered_diagnostic(run: &Value, diag: &Value) -> bool {
    if run["op"].as_str() != Some("test") {
        return false;
    }
    let Some(code) = diag["code"].as_str() else {
        return false;
    };
    run["metrics"]["tests"].as_array().is_some_and(|tests| {
        tests.iter().any(|t| {
            format!(
                "{}.{}",
                t["module"].as_str().unwrap_or(""),
                t["name"].as_str().unwrap_or("")
            ) == code
        })
    })
}

fn format_test_metrics(ws: &Workspace, run: &Value) -> Option<String> {
    let tests = run["metrics"]["tests"]
        .as_array()
        .filter(|t| !t.is_empty())?;
    let status = |t: &Value| t["status"].as_str().unwrap_or("").to_string();
    let count = |s: &str| tests.iter().filter(|t| status(t) == s).count();
    let mut out = format!(
        "tests: {} total, {} passed, {} failed, {} errors, {} skipped",
        tests.len(),
        count("pass"),
        count("fail"),
        count("error"),
        count("skip"),
    );
    if let Some(seed) = run["metrics"]["seed"].as_u64() {
        out.push_str(&format!(" (seed {seed}; pass `seed` to reproduce)"));
    }
    out.push('\n');

    let times = sim_times(run);
    let is_failure = |t: &&Value| matches!(status(t).as_str(), "fail" | "error");
    let mut ordered: Vec<&Value> = tests.iter().filter(is_failure).collect();
    ordered.extend(tests.iter().filter(|t| !is_failure(t)));
    for t in ordered.iter().take(MAX_LISTED) {
        let qualified = format!(
            "{}.{}",
            t["module"].as_str().unwrap_or("?"),
            t["name"].as_str().unwrap_or("?")
        );
        let label = match status(t).as_str() {
            "pass" => "PASS",
            "fail" => "FAIL",
            "skip" => "SKIP",
            "error" => "ERROR",
            _ => "?",
        };
        let mut line = format!("  {label} {qualified}");
        if is_failure(t) {
            if let Some(file) = t["file"].as_str() {
                line.push_str(&format!(" at {}", display_path(ws, file)));
                if let Some(l) = t["line"].as_u64() {
                    line.push_str(&format!(":{l}"));
                }
            }
            if let Some(time) = times.get(&qualified) {
                line.push_str(&format!(", failed at sim time {time}"));
            }
        }
        out.push_str(&line);
        out.push('\n');
        if is_failure(t)
            && let Some(msg) = t["message"].as_str()
        {
            for l in msg.lines().take(MESSAGE_LINES) {
                out.push_str(&format!(
                    "      {}\n",
                    clip_line(l.trim_end(), MESSAGE_LINE_CHARS)
                ));
            }
            if msg.lines().count() > MESSAGE_LINES {
                out.push_str(&format!(
                    "      {}\n",
                    truncation_marker(msg.lines().count() - MESSAGE_LINES)
                ));
            }
        }
    }
    if ordered.len() > MAX_LISTED {
        out.push_str(&format!(
            "  {}\n",
            truncation_marker(ordered.len() - MAX_LISTED)
        ));
    }

    let failed = ordered.iter().any(is_failure);
    let wave = artifact_paths(run)
        .into_iter()
        .find(|p| p.ends_with(".fst") || p.ends_with(".vcd"));
    match wave {
        Some(p) => out.push_str(&format!(
            "waveform: {} (inspect with list_signals / read_waveform, path = that file)\n",
            display_path(ws, &p)
        )),
        None if failed => out.push_str(
            "waveform: none recorded (set `waves = true` under [test] in indie.toml and re-run to \
             get one for read_waveform)\n",
        ),
        None => {}
    }
    Some(out)
}

fn artifact_paths(run: &Value) -> Vec<String> {
    run["artifacts"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| p.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

static CASE_SPLIT: &str = "<testcase ";
static ATTR_CLASS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^classname="([^"]*)"\s+name="([^"]*)""#).unwrap());
static PROP_STOP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"name="sim_time_stop"\s+value="([0-9.eE+-]+)""#).unwrap());
static PROP_UNIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"name="sim_time_unit"\s+value="([a-z]+)""#).unwrap());

/// `module.name` to the simulation time at which that test stopped (`62ns`), read from the
/// run's `results.xml` (cocotb records absolute simulation times there). Best effort: an
/// unreadable file or a missing property just means no time is shown.
fn sim_times(run: &Value) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(path) = artifact_paths(run)
        .into_iter()
        .find(|p| p.ends_with("results.xml"))
    else {
        return out;
    };
    let Ok(xml) = std::fs::read_to_string(path) else {
        return out;
    };
    for case in xml.split(CASE_SPLIT).skip(1) {
        let Some(c) = ATTR_CLASS.captures(case) else {
            continue;
        };
        let (Some(stop), Some(unit)) = (PROP_STOP.captures(case), PROP_UNIT.captures(case)) else {
            continue;
        };
        out.insert(
            format!("{}.{}", &c[1], &c[2]),
            format_time(&stop[1], &unit[1]),
        );
    }
    out
}

/// `70.0` + `ns` -> `70ns`; `62.5` stays `62.5ns`.
fn format_time(value: &str, unit: &str) -> String {
    match value.parse::<f64>() {
        Ok(v) if v.fract() == 0.0 && v.abs() < 1e15 => format!("{}{unit}", v as i64),
        Ok(v) => format!("{v}{unit}"),
        Err(_) => format!("{value}{unit}"),
    }
}

fn format_formal_metrics(ws: &Workspace, run: &Value) -> Option<String> {
    let tasks = run["metrics"]["tasks"]
        .as_array()
        .filter(|t| !t.is_empty())?;
    let run_dir = display_path(ws, run["run_dir"].as_str().unwrap_or(""));
    let mut out = String::from("tasks:\n");
    let mut traces: Vec<String> = Vec::new();
    for t in tasks {
        let verdict = t["verdict"]
            .as_str()
            .map_or("no result".to_string(), |v| v.to_ascii_uppercase());
        let mut details = Vec::new();
        if let Some(rc) = t["return_code"].as_i64() {
            details.push(format!("rc {rc}"));
        }
        if let Some(e) = t["engine"].as_str() {
            details.push(e.to_string());
        }
        if let Some(s) = t["steps_checked"].as_u64() {
            details.push(format!("{s} steps"));
        }
        if t["proved_by_induction"].as_bool() == Some(true) {
            details.push("proved by induction".into());
        }
        let failures = t["failures"].as_array().map_or(0, Vec::len);
        let reached = t["reached"].as_array().map_or(0, Vec::len);
        if failures > 0 {
            details.push(format!("{failures} failing"));
        }
        if reached > 0 {
            details.push(format!("{reached} cover(s) reached"));
        }
        out.push_str(&format!(
            "  {}: {verdict} ({})\n",
            t["task"].as_str().unwrap_or("?"),
            details.join(", ")
        ));
        for p in t["failures"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(t["reached"].as_array().into_iter().flatten())
            .filter_map(|p| p["trace"].as_str())
            .chain(
                t["traces"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str),
            )
        {
            let full = format!("{run_dir}/{p}");
            if !traces.contains(&full) {
                traces.push(full);
            }
        }
    }
    if !traces.is_empty() {
        out.push_str("traces (open with list_signals / read_waveform, path = the file):\n");
        for t in traces.iter().take(MAX_LISTED) {
            out.push_str(&format!("  {t}\n"));
        }
        if traces.len() > MAX_LISTED {
            out.push_str(&format!(
                "  {}\n",
                truncation_marker(traces.len() - MAX_LISTED)
            ));
        }
    }
    Some(out)
}

fn format_equiv_metrics(_ws: &Workspace, run: &Value) -> Option<String> {
    let m = &run["metrics"];
    let verdict = m["verdict"].as_str().map(str::to_ascii_uppercase);
    let parts = m["partitions"].as_array();
    if verdict.is_none() && parts.is_none_or(|p| p.is_empty()) {
        return None;
    }
    let mut out = format!(
        "equivalence: {} (strategy {}, gate {})\n",
        verdict.unwrap_or_else(|| "no verdict".into()),
        m["strategy"].as_str().unwrap_or("?"),
        m["gate"].as_str().unwrap_or("?"),
    );
    if let Some(parts) = parts.filter(|p| !p.is_empty()) {
        // Problems first: that is what the agent needs to act on.
        let mut ordered: Vec<&Value> = parts.iter().collect();
        ordered.sort_by_key(|p| p["status"].as_str() == Some("proven"));
        out.push_str(&format!("partitions ({}):\n", ordered.len()));
        for p in ordered.iter().take(MAX_LISTED) {
            out.push_str(&format!(
                "  {}: {} ({})\n",
                p["name"].as_str().unwrap_or("?"),
                p["status"].as_str().unwrap_or("?"),
                p["strategy"].as_str().unwrap_or("?"),
            ));
        }
        if ordered.len() > MAX_LISTED {
            out.push_str(&format!(
                "  {}\n",
                truncation_marker(ordered.len() - MAX_LISTED)
            ));
        }
    }
    Some(out)
}
