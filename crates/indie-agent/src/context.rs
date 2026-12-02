//! Context packing: when the person asks about a failure, the first user message carries the
//! project name and the latest lint / sim / synth run summaries with their errors, cut to a
//! token budget. It goes in the user message, not the system prompt, so the cached prefix
//! (tools + system) stays identical between questions.

use std::path::Path;

use indie_core::Workspace;
use serde_json::Value;

/// Rough size of the packed context, in tokens (estimated at 4 characters per token).
pub const DEFAULT_CONTEXT_BUDGET_TOKENS: usize = 3_000;

const OPS: [&str; 3] = ["sim", "lint", "synth"];
const MAX_ERRORS_PER_RUN: usize = 8;
const MAX_LINE_CHARS: usize = 300;
const LOG_TAIL_LINES: usize = 12;

/// A recorded run plus the tail of its log, as inputs to [`pack_run_context`].
#[derive(Debug, Clone)]
pub struct RunSnapshot {
    pub op: String,
    /// The `run.json` document.
    pub record: Value,
    pub log_tail: Option<String>,
}

/// Does this question look like it's about something that went wrong?
pub fn is_failure_question(question: &str) -> bool {
    const WORDS: [&str; 21] = [
        "fail",
        "error",
        "why",
        "broken",
        "break",
        "bug",
        "wrong",
        "not work",
        "doesn't",
        "doesnt",
        "won't",
        "assert",
        "mismatch",
        "timeout",
        "hang",
        "stuck",
        "crash",
        "fix",
        "debug",
        "warning",
        "violation",
    ];
    let q = question.to_lowercase();
    WORDS.iter().any(|w| q.contains(w))
}

/// Latest runs of every operation, for failure questions. `None` when the question isn't about
/// a failure or nothing has been run yet.
pub fn failure_context(ws: &Workspace, question: &str, budget_tokens: usize) -> Option<String> {
    if !is_failure_question(question) {
        return None;
    }
    let snaps = latest_snapshots(ws);
    pack_run_context(
        &ws.project.manifest.project.name,
        &ws.project.manifest.project.top,
        ws.project.root(),
        &snaps,
        budget_tokens,
    )
}

/// Everything that goes in the first user message besides the question: the failure context
/// and, when `[agent] guide` is on for `provider` ("claude", "local"), the guide excerpts.
pub fn agent_context(ws: &Workspace, question: &str, provider: &str) -> Option<String> {
    let guide =
        crate::guide::guide_enabled(ws.project.manifest.agent.as_ref(), provider).then(|| {
            crate::guide::context_block(question, Some(ws), crate::guide::DEFAULT_BUDGET_TOKENS)
        });
    let failure = failure_context(ws, question, DEFAULT_CONTEXT_BUDGET_TOKENS);
    match (guide, failure) {
        (Some(g), Some(f)) => Some(format!("{g}\n\n{f}")),
        (g, f) => g.or(f),
    }
}

/// The newest run of every operation in [`OPS`] with its log tail.
pub(crate) fn latest_snapshots(ws: &Workspace) -> Vec<RunSnapshot> {
    OPS.iter()
        .filter_map(|op| {
            let record = ws.latest_run(op)?;
            let log_tail = record
                .get("run_dir")
                .and_then(Value::as_str)
                .and_then(|d| std::fs::read_to_string(Path::new(d).join("log.txt")).ok())
                .map(|log| tail_lines(&log, LOG_TAIL_LINES));
            Some(RunSnapshot {
                op: (*op).to_string(),
                record,
                log_tail,
            })
        })
        .collect()
}

fn tail_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let head: String = s.chars().take(max).collect();
        format!("{head}...")
    }
}

fn rel(path: &str, root: &Path) -> String {
    Path::new(path)
        .strip_prefix(root)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| path.replace('\\', "/"))
}

/// Pure packing logic. Failed runs come first and get their errors and log tail; passing runs
/// get one line. Sections are dropped, never cut mid-line, once the budget is exhausted.
pub fn pack_run_context(
    name: &str,
    top: &str,
    root: &Path,
    snaps: &[RunSnapshot],
    budget_tokens: usize,
) -> Option<String> {
    if snaps.is_empty() {
        return None;
    }
    let budget_chars = budget_tokens.saturating_mul(4);
    let mut ordered: Vec<&RunSnapshot> = snaps.iter().collect();
    ordered.sort_by_key(|s| s.record.get("ok").and_then(Value::as_bool).unwrap_or(false));

    let mut out = format!("<project_context>\nProject: {name} (top module: {top})\nLatest runs:\n");
    let mut omitted = 0;
    for s in ordered {
        let section = render_run(s, root);
        if out.len() + section.len() + 24 > budget_chars {
            omitted += 1;
            continue;
        }
        out.push_str(&section);
    }
    if omitted > 0 {
        out.push_str(&format!(
            "[{omitted} more run summaries omitted to fit the context budget; use the read-run tool]\n"
        ));
    }
    out.push_str("</project_context>");
    Some(out)
}

fn render_run(s: &RunSnapshot, root: &Path) -> String {
    let r = &s.record;
    let ok = r.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let summary = r.get("summary").and_then(Value::as_str).unwrap_or("");
    let started = r.get("started").and_then(Value::as_str).unwrap_or("");
    let status = if ok { "ok" } else { "FAILED" };
    let mut out = format!(
        "- {} {status}: {} ({started})\n",
        s.op,
        clip(summary, MAX_LINE_CHARS)
    );
    if ok {
        return out;
    }
    if let Some(m) = r
        .get("metrics")
        .filter(|m| m.as_object().is_some_and(|o| !o.is_empty()))
    {
        out.push_str(&format!("  metrics: {}\n", clip(&m.to_string(), 400)));
    }
    let diags: Vec<&Value> = r
        .get("diagnostics")
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    let is_error = |d: &&Value| d.get("severity").and_then(Value::as_str) == Some("error");
    let errors: Vec<&Value> = diags.iter().copied().filter(is_error).collect();
    for d in errors.iter().take(MAX_ERRORS_PER_RUN) {
        let msg = d.get("message").and_then(Value::as_str).unwrap_or("");
        let loc = match (
            d.get("file").and_then(Value::as_str),
            d.get("line").and_then(Value::as_u64),
        ) {
            (Some(f), Some(l)) => format!("{}:{l}: ", rel(f, root)),
            (Some(f), None) => format!("{}: ", rel(f, root)),
            _ => String::new(),
        };
        out.push_str(&format!("  error: {loc}{}\n", clip(msg, MAX_LINE_CHARS)));
    }
    if errors.len() > MAX_ERRORS_PER_RUN {
        out.push_str(&format!(
            "  ... and {} more errors\n",
            errors.len() - MAX_ERRORS_PER_RUN
        ));
    }
    if let Some(tail) = s.log_tail.as_deref().filter(|t| !t.trim().is_empty()) {
        out.push_str("  log tail:\n");
        for line in tail.lines() {
            out.push_str(&format!("    {}\n", clip(line, MAX_LINE_CHARS)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn snap(op: &str, ok: bool, errors: usize) -> RunSnapshot {
        let diags: Vec<Value> = (0..errors)
            .map(|i| {
                json!({"severity": "error", "tool": "iverilog", "file": format!("/p/rtl/f{i}.v"),
                       "line": 3 + i, "message": format!("syntax error {i}")})
            })
            .collect();
        RunSnapshot {
            op: op.into(),
            record: json!({"op": op, "ok": ok, "summary": format!("{op} summary"),
                           "started": "2026-11-26T10:00:00", "diagnostics": diags,
                           "metrics": {"verdict": if ok {"pass"} else {"fail"}}}),
            log_tail: Some("line a\nFAIL at 40ns".into()),
        }
    }

    #[test]
    fn failure_questions_are_detected() {
        assert!(is_failure_question("why does sim fail?"));
        assert!(is_failure_question("The testbench doesn't pass"));
        assert!(!is_failure_question("explain the counter module"));
    }

    #[test]
    fn failed_runs_come_first_with_errors_and_log_tail() {
        let ctx = pack_run_context(
            "demo",
            "counter",
            Path::new("/p"),
            &[snap("lint", true, 0), snap("sim", false, 2)],
            3000,
        )
        .unwrap();
        assert!(ctx.starts_with("<project_context>"));
        assert!(ctx.ends_with("</project_context>"));
        let sim = ctx.find("- sim FAILED").unwrap();
        let lint = ctx.find("- lint ok").unwrap();
        assert!(sim < lint);
        assert!(ctx.contains("error: rtl/f0.v:3: syntax error 0"));
        assert!(ctx.contains("FAIL at 40ns"));
        assert!(ctx.contains("verdict"));
    }

    #[test]
    fn budget_is_respected_and_noted() {
        let snaps = [
            snap("sim", false, 8),
            snap("lint", false, 8),
            snap("synth", false, 8),
        ];
        let full = pack_run_context("d", "t", Path::new("/p"), &snaps, 100_000).unwrap();
        assert!(!full.contains("omitted"));
        let small = pack_run_context("d", "t", Path::new("/p"), &snaps, 250).unwrap();
        assert!(small.len() <= 250 * 4 + 200, "{}", small.len());
        assert!(small.contains("omitted to fit"));
        assert!(small.len() < full.len());
    }

    #[test]
    fn many_errors_are_capped_and_no_runs_means_no_context() {
        let ctx =
            pack_run_context("d", "t", Path::new("/p"), &[snap("sim", false, 20)], 10_000).unwrap();
        assert!(ctx.contains("... and 12 more errors"));
        assert!(pack_run_context("d", "t", Path::new("/p"), &[], 100).is_none());
    }
}
