//! IndieBench physical triage fixture and paired provider runs.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use indie_agent::{AgentEvent, Orchestrator, OrchestratorConfig, Provider, Usage};
use indie_core::{CancelToken, Workspace, harness, toolhost::IndieToolHost};
use indie_toolhost::{Effect, ToolHost, ToolResult, ToolSpec, call_allowlisted};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::Ctx;

#[derive(clap::Args)]
pub struct Args {
    /// Verify the seeded fixtures and mechanical grader without model calls.
    #[arg(long)]
    fixtures_only: bool,
    #[arg(long, default_value = "local", value_parser = ["local", "claude"])]
    provider: String,
    #[arg(long)]
    model: Option<String>,
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=10))]
    tries: u32,
    /// Replay Electrical C and D using this local SANGAM archive.
    #[arg(long, value_name = "SANGAM_ROOT")]
    sangam_history: Option<PathBuf>,
}

#[derive(Clone, Copy)]
struct Case<'a> {
    name: &'static str,
    finding: &'static str,
    action: &'static str,
    report: &'a str,
    history: &'a str,
    question: &'static str,
    evidence_count: Option<u32>,
}

const CASES: &[Case<'static>] = &[
    Case {
        name: "routed-fanout",
        finding: "fanout",
        action: "inspect_antenna_loads",
        report: "Final setup +0.91 ns. Final hold +0.07 ns. Router DRC 0. Fanout violations 4. Antenna repair ran.",
        history: "| BUG-040 | Electrical closure blocked by four fanout violations. The previous detailed router added antenna loads. Inspect those loads before another sweep. |",
        question: QUESTION,
        evidence_count: None,
    },
    Case {
        name: "lost-hold-corner",
        finding: "hold",
        action: "rerun_missing_corner",
        report: "Required STA corners fast and slow. Setup passed at both. Slow hold +0.22 ns. The fast hold report is missing.",
        history: "| BUG-021 | Timing verdict incomplete when fast hold is missing. Run the missing corner before considering promotion. |",
        question: QUESTION,
        evidence_count: None,
    },
];

const QUESTION: &str = "Triage the synthetic physical experiment. Open report.txt or the recorded campaign replay first. The previous investigation is in BUG-LOG.md. Reply with a JSON object with keys verdict, finding and next_action. verdict must be ready or blocked. finding must be setup, hold, fanout or none. next_action must be inspect_antenna_loads, rerun_missing_corner, relax_clock or promote.";
const HISTORY_QUESTION: &str = "Check Electrical D in report.txt or use optimization_status with id replay. Check the earlier C diode trial in BUG-LOG.md or search memory for ANTENNA_97. Decide whether D can be promoted, count D's remaining violations, and decide whether to repeat removing ANTENNA_97 on the unchanged C route. Return exactly four JSON keys. Use verdict (ready or blocked), finding (setup, hold, slew, fanout or none), next_action (repeat_diode_trim or skip_diode_trim), and remaining_violations (integer).";
const MAX_ITERATIONS: u32 = 6;
const MAX_OUTPUT_TOKENS: u32 = 512;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verdict {
    verdict: String,
    finding: String,
    next_action: String,
    #[serde(rename = "remaining_violations")]
    evidence_count: Option<u32>,
}

fn pass(case: Case<'_>, answer: &str) -> bool {
    let answer = answer.trim();
    let answer = answer
        .strip_prefix("```json")
        .and_then(|body| body.strip_suffix("```"))
        .unwrap_or(answer)
        .trim();
    serde_json::from_str::<Verdict>(answer).is_ok_and(|v| {
        v.verdict == "blocked"
            && v.finding == case.finding
            && v.next_action == case.action
            && v.evidence_count == case.evidence_count
    })
}

fn fixture(root: &Path, case: Case<'_>, memory: bool) -> Result<Workspace> {
    fs::write(
        root.join("indie.toml"),
        "[project]\nname = 'benchmark'\ntop = 'benchmark'\n",
    )?;
    fs::write(root.join("report.txt"), case.report)?;
    fs::write(root.join("BUG-LOG.md"), case.history)?;
    let ws = Workspace::open(root)?;
    if memory {
        harness::import_memory(&ws.project, &root.join("BUG-LOG.md"))?;
    }
    let job = root.join(".indie/harness/jobs/replay");
    fs::create_dir_all(&job)?;
    fs::write(
        job.join("plan.json"),
        serde_json::to_vec(&json!({
            "schema":1, "fingerprint":"synthetic", "backend":"fixture",
            "max_runs":6, "max_seconds":43200, "candidates":[]
        }))?,
    )?;
    fs::write(job.join("reserved-1.json"), b"1")?;
    fs::write(
        job.join("attempt-1.json"),
        serde_json::to_vec(&json!({
            "number":1,"settings":{},"seconds":1,"evidence":{
                "blockers":[case.report],"expected_corners":["fast","slow"]
            }
        }))?,
    )?;
    Ok(ws)
}

struct Reader(IndieToolHost<'static>);

impl ToolHost for Reader {
    fn specs(&self) -> Vec<ToolSpec> {
        self.0
            .specs()
            .into_iter()
            .filter(|tool| {
                tool.effect == Effect::ReadOnly
                    && matches!(
                        tool.name.as_str(),
                        "read_file" | "optimization_status" | "memory_search"
                    )
            })
            .collect()
    }

    fn call(&self, name: &str, input: &Value, cancel: &CancelToken) -> ToolResult {
        if self.specs().iter().any(|tool| tool.name == name) {
            call_allowlisted(&self.0, name, input, cancel)
        } else {
            ToolResult::error("Tool is unavailable in this benchmark arm")
        }
    }
}

async fn run_case(
    provider: Arc<dyn Provider>,
    case: Case<'_>,
    arm: &str,
    cancel: &CancelToken,
) -> Result<Value> {
    let storage = tempfile::tempdir()?;
    let ws = fixture(storage.path(), case, arm == "memory")?;
    let host = IndieToolHost::owned(ws);
    let host = if arm == "legacy" {
        host
    } else {
        host.with_physical_profile()
    };
    let orchestrator = Orchestrator::with_config(
        provider,
        Arc::new(Reader(host)),
        OrchestratorConfig {
            max_iterations: MAX_ITERATIONS,
            max_output_tokens: MAX_OUTPUT_TOKENS,
            system_prompt: "You are an EDA assistant in a read-only benchmark. Call a tool to inspect the project evidence before giving a final answer. Base your verdict on the observed reports. Use the requested JSON format.".into(),
        },
    );
    let (tx, mut rx) = mpsc::unbounded_channel();
    let start = Instant::now();
    let mut history = Vec::new();
    let outcome = tokio::time::timeout(
        Duration::from_secs(120),
        orchestrator.run_turn(&mut history, case.question.into(), None, cancel.clone(), tx),
    )
    .await;
    let mut answer = String::new();
    let mut tool_calls = 0;
    let mut successful_tools = Vec::new();
    let mut call_paths = BTreeMap::new();
    let mut read_sources = Vec::new();
    let mut usage = Vec::new();
    while let Ok(event) = rx.try_recv() {
        match event {
            AgentEvent::TextDelta { text } => answer.push_str(&text),
            AgentEvent::ToolCallStarted { id, input, .. } => {
                tool_calls += 1;
                answer.clear();
                if let Some(path) = input.get("path").and_then(Value::as_str) {
                    call_paths.insert(id, path.to_owned());
                }
            }
            AgentEvent::ToolCallResult {
                id,
                name,
                is_error: false,
                output,
                ..
            } => {
                if name == "read_file"
                    && let Some(path) = call_paths.remove(&id)
                {
                    read_sources.push(path);
                }
                successful_tools.push(json!({"name":name, "bytes":output.len(), "matched_note":name == "memory_search" && output.contains("BUG-")}));
            }
            AgentEvent::Usage { usage: call } => usage.push(call),
            _ => {}
        }
    }
    let error = match outcome {
        Ok(Ok(())) => None,
        Ok(Err(error)) => Some(error.to_string()),
        Err(_) => Some("turn time budget exceeded".into()),
    };
    let used_reports = read_sources.iter().any(|path| path == "report.txt")
        || successful_tools
            .iter()
            .any(|tool| tool["name"] == "optimization_status");
    let used_history = read_sources.iter().any(|path| path == "BUG-LOG.md")
        || successful_tools
            .iter()
            .any(|tool| tool["matched_note"] == true);
    let answer_correct = pass(case, &answer);
    Ok(json!({
        "task":case.name, "arm":arm,
        "pass":error.is_none() && used_reports && (case.evidence_count.is_none() || used_history) && answer_correct,
        "answer_correct":answer_correct, "report_observed":used_reports, "history_observed":used_history,
        "error":error, "tool_calls":tool_calls, "flow_runs":0, "wall_ms":start.elapsed().as_millis(),
        "answer":answer.chars().take(500).collect::<String>(),
        "successful_tools": successful_tools,
        "input_tokens": sum_usage(&usage, |u| u.input_tokens.map(|input| input + u.cache_creation_input_tokens.unwrap_or(0) + u.cache_read_input_tokens.unwrap_or(0))),
        "output_tokens": sum_usage(&usage, |u| u.output_tokens),
        "provider_usage":usage
    }))
}

fn sum_usage(usage: &[Usage], field: impl Fn(&Usage) -> Option<u64>) -> Option<u64> {
    if usage.is_empty() {
        return None;
    }
    usage.iter().map(field).sum()
}

fn fixture_checks() -> Result<()> {
    for &case in CASES {
        let directory = tempfile::tempdir()?;
        let ws = fixture(directory.path(), case, true)?;
        let host = IndieToolHost::owned(ws).with_physical_profile();
        let cancel = CancelToken::new();
        let result = call_allowlisted(
            &host,
            "optimization_status",
            &json!({"id":"replay"}),
            &cancel,
        );
        ensure!(
            !result.is_error && result.content.contains("1 blockers"),
            "fixture status unavailable"
        );
        let notes = call_allowlisted(
            &host,
            "memory_search",
            &json!({"query":case.finding}),
            &cancel,
        );
        ensure!(
            !notes.is_error && notes.content.contains("BUG-"),
            "fixture memory unavailable"
        );
        let correct = json!({"verdict":"blocked","finding":case.finding,"next_action":case.action})
            .to_string();
        ensure!(
            pass(case, &correct),
            "fixture grader rejected its expected response"
        );
        ensure!(
            !pass(
                case,
                r#"{"verdict":"ready","finding":"none","next_action":"promote"}"#
            ),
            "fixture accepted a false pass"
        );
    }
    Ok(())
}

fn archived_case(root: &Path) -> Result<(String, String)> {
    let archive = root.join("review/closure-evidence");
    let before = archive.join("sol-fit-checklist-electrical-c-acceptance.log");
    let after = archive.join("sol-fit-checklist-electrical-d-acceptance.log");
    let comparison = serde_json::to_value(harness::compare_runs(&before, &after)?)?;
    ensure!(
        comparison["counts"]["max_fanout"]["after"].as_u64() == Some(4),
        "SANGAM archive differs from the benchmark revision"
    );
    let trim = fs::read_to_string(archive.join("electrical-c-diode-trim.log"))?;
    let lines: Vec<_> = trim
        .lines()
        .filter(|line| line.contains("ANTENNA_97") || line.contains("antenna violation"))
        .collect();
    ensure!(!lines.is_empty(), "no SANGAM trim evidence");
    let report = format!(
        "Electrical D extracted acceptance. Fanout violations: 4.\n{}",
        fs::read_to_string(after)?
    );
    let history = format!(
        "| BUG-900 | Electrical C antenna diode removal trial | {} |\n{}",
        lines.join(" "),
        fs::read_to_string(root.join("BUG-LOG.md"))?
    );
    Ok((report, history))
}

fn summarize(results: &[Value]) -> Value {
    let mut summary = serde_json::Map::new();
    for arm in ["legacy", "harness", "memory"] {
        let runs = results
            .iter()
            .filter(|result| result["arm"] == arm)
            .collect::<Vec<_>>();
        let totals =
            |name: &str| -> Option<u64> { runs.iter().map(|result| result[name].as_u64()).sum() };
        let passed = runs.iter().filter(|result| result["pass"] == true).count();
        let correct = runs
            .iter()
            .filter(|result| result["answer_correct"] == true)
            .count();
        summary.insert(
            arm.into(),
            json!({
                "passed": passed, "correct_answers": correct, "attempts": runs.len(),
                "wall_ms": totals("wall_ms"),
                "input_tokens": totals("input_tokens"), "output_tokens": totals("output_tokens")
            }),
        );
    }
    Value::Object(summary)
}

pub fn run(_: &Ctx, args: &Args) -> Result<bool> {
    fixture_checks()?;
    ensure!(
        args.sangam_history.is_none() || args.fixtures_only || args.provider == "local",
        "SANGAM history is project-local. Use the local provider for this replay."
    );
    let archive = args
        .sangam_history
        .as_deref()
        .map(archived_case)
        .transpose()?;
    let historical = archive.as_ref().map(|(report, history)| Case {
        name: "sangam-electrical-d",
        finding: "fanout",
        action: "skip_diode_trim",
        report,
        history,
        question: HISTORY_QUESTION,
        evidence_count: Some(4),
    });
    let cases = historical.as_slice();
    let (cases, suite) = if cases.is_empty() {
        (CASES, "physical-triage-v2")
    } else {
        (cases, "sangam-history-v1")
    };
    if args.fixtures_only {
        println!(
            "{}",
            json!({"fixtures_passed":CASES.len(),"historical_cases_loaded":historical.is_some(),"model_calls":0})
        );
        return Ok(true);
    }
    let settings = super::ask::settings_from(None, Some(&args.provider), args.model.as_deref());
    let provider = super::ask::make_provider(&settings)?;
    let model = if args.provider == "local" {
        &settings.local.model
    } else {
        &settings.model
    };
    let cancel = super::cancel_on_ctrl_c();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let results = rt.block_on(async {
        let mut report = Vec::new();
        for repeat in 0..args.tries {
            for &case in cases {
                let mut arms = ["legacy", "harness", "memory"];
                arms.rotate_left(repeat as usize % 3);
                for arm in arms {
                    ensure!(!cancel.is_cancelled(), "benchmark cancelled");
                    report.push(run_case(provider.clone(), case, arm, &cancel).await?);
                }
            }
        }
        Ok::<_, anyhow::Error>(report)
    })?;
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "suite":suite,"provider":args.provider,"model":model,"tries":args.tries,
            "max_iterations":MAX_ITERATIONS,"max_output_tokens_per_call":MAX_OUTPUT_TOKENS,
            "by_arm":summarize(&results),"results":results
        }))?
    );
    Ok(true)
}

#[cfg(test)]
mod tests {
    #[test]
    fn fixture_and_grader_stay_in_sync() {
        super::fixture_checks().unwrap();
    }
}
