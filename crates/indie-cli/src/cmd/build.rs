//! `indie build`: the autopilot. The pipeline (lint, sim, formal, synth, flow, signoff) is fixed
//! code in `indie-core`; a model only writes and repairs RTL, and every file it writes is a
//! proposal a person approves (ADR-018). This file wires the terminal: events out, approvals in.

use std::io::{BufRead, IsTerminal, Write};
use std::sync::atomic::Ordering;

use anyhow::Result;
use indie_agent::autopilot::ProviderAuthor;
use indie_core::Workspace;
use indie_core::autopilot::{
    ApproveAll, Approver, AutopilotEvent, Budget, CoreSteps, Decision, Io, ModelActivity,
    NoApprover, Outcome, ProposalBatch, Request, Step,
};
use indie_core::{CancelToken, autopilot};

use super::Ctx;
use super::ask::{install_ctrl_c, make_provider, settings_for};

/// A whole Verilog file plus its testbench fits in this; a model that rambles past it is cut off
/// instead of running for minutes (the first real try with a 3B model wrote 16000 tokens of nothing).
const MAX_ROUND_OUTPUT_TOKENS: u32 = 6000;

/// Build a design with the autopilot: lint, sim, formal, synth, flow and signoff, with a model that
/// writes the first RTL from a prompt and repairs failing steps.
///
/// The model never runs a step and never gets a shell. Every file it writes is shown as a diff
/// and written only after you approve the batch (one question per model round). `--approve-all`
/// is the only way to skip the question, and it is recorded in the run. With no prompt, your own
/// RTL goes through the same steps and the model is used only if you pass `--repair`.
///
/// Stops, with a report, on a failed step, an exhausted budget (`[agent] autopilot_*` in
/// indie.toml) or Ctrl+C. Without a terminal or `--approve-all`, `--json` reads one JSON line per
/// batch from stdin: {"decision":"approve"} or {"decision":"reject"}; end of input stops the run as
/// waiting_for_approval.
#[derive(clap::Args)]
#[command(after_help = "Examples:\n  \
indie build \"a UART transmitter, 8N1, parameterized baud divider\"\n  \
indie build \"an 8-bit counter\" --until sim --approve-all --provider local\n  \
indie build --rtl rtl/alu.v --tb tb/tb_alu.v      your own files, no model\n  \
indie build --repair                              your project, the model may fix failures\n  \
indie build --check                               which steps would run now, what the others need\n  \
indie --json build \"a FIFO\" --approve-all         one JSON event per line")]
pub struct Args {
    /// What to build. Omit it to run the pipeline on the project's own files.
    #[arg(conflicts_with = "rtl")]
    prompt: Option<String>,
    /// Use these RTL files (paths or globs inside the project) instead of `[sources] rtl`. No model
    /// writes anything.
    #[arg(long, num_args = 1.., value_name = "FILE")]
    rtl: Vec<String>,
    /// With --rtl: the testbench files, instead of `[sim] testbench`.
    #[arg(long, num_args = 1.., value_name = "FILE", requires = "rtl")]
    tb: Vec<String>,
    /// Without a prompt: let the model propose fixes for a failing lint, sim, formal or synth step.
    #[arg(long)]
    repair: bool,
    /// Stop after this step: lint, sim, formal, synth, flow or signoff (default signoff).
    #[arg(long, value_parser = ["lint", "sim", "formal", "synth", "flow", "signoff"], value_name = "STEP")]
    until: Option<String>,
    /// Run formal verification even when the RTL has no assertions.
    #[arg(long, conflicts_with = "no_formal")]
    formal: bool,
    /// Never run formal verification.
    #[arg(long)]
    no_formal: bool,
    /// Approve every proposed file without asking. For unattended runs; printed at the start and
    /// recorded in the run record. Only .v/.sv/.vh/.svh files and a missing [sim] section can be written.
    #[arg(long)]
    approve_all: bool,
    /// Which model: `claude` (cloud, needs a key) or `local` (Ollama or another local server).
    #[arg(long, value_parser = ["claude", "local"])]
    provider: Option<String>,
    /// Model ID for this run (overrides `INDIE_MODEL` / `INDIE_LOCAL_MODEL` and `[agent]`).
    #[arg(long)]
    model: Option<String>,
    /// Show which steps would run now and what the others need (a PDK, a clock, a testbench),
    /// then exit. Nothing runs and no model is asked.
    #[arg(long)]
    check: bool,
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let mut ws = Workspace::open(&ctx.dir)?;
    if !args.rtl.is_empty() {
        autopilot::override_sources(&mut ws, &args.rtl, &args.tb)?;
    }
    if args.check {
        let steps = autopilot::readiness(&ws, args.prompt.is_some());
        if ctx.json {
            println!("{}", serde_json::to_string(&steps)?);
        } else {
            for r in &steps {
                let note = r.note.map(|n| format!("  {n}")).unwrap_or_default();
                println!("{:<8} {:<8}{note}", r.step.name(), r.state);
            }
        }
        return Ok(true);
    }
    let budget = Budget::from_section(ws.project.manifest.agent.as_ref());
    let wants_model = args.prompt.is_some() || args.repair;
    let settings = settings_for(&ws, args.provider.as_deref(), args.model.as_deref());
    let mut req = Request::new(args.prompt.clone());
    req.repair = args.repair;
    req.approve_all = args.approve_all;
    req.until = args
        .until
        .as_deref()
        .and_then(Step::parse)
        .unwrap_or(Step::Signoff);
    req.formal = match (args.formal, args.no_formal) {
        (true, _) => Some(true),
        (_, true) => Some(false),
        _ => None,
    };
    let mut author = if wants_model {
        let provider = make_provider(&settings)?;
        req.provider = settings.provider_label();
        req.model = settings.active_model().to_string();
        Some(ProviderAuthor::new(
            provider,
            settings.max_output_tokens.min(MAX_ROUND_OUTPUT_TOKENS),
        ))
    } else {
        None
    };

    let (cancel, prompting) = install_ctrl_c();
    let interactive = std::io::stdin().is_terminal() && !ctx.json;
    let mut approver: Box<dyn Approver> = if args.approve_all {
        Box::new(ApproveAll)
    } else if ctx.json {
        Box::new(JsonApprover)
    } else if interactive {
        Box::new(TtyApprover {
            prompting: prompting.clone(),
        })
    } else {
        Box::new(NoApprover)
    };
    if args.approve_all {
        eprintln!(
            "--approve-all: every file the model proposes will be written without asking \
             (Verilog files only). This is recorded in the run."
        );
    }

    let json = ctx.json;
    let mut sink = move |e: &AutopilotEvent| {
        if json {
            if let Ok(line) = serde_json::to_string(e) {
                println!("{line}");
            }
        } else {
            print_event(e);
        }
    };
    let record = autopilot::run(
        &mut ws,
        &req,
        &budget,
        Io {
            author: author.as_mut().map(|a| a as &mut dyn autopilot::Author),
            approver: approver.as_mut(),
            runner: &CoreSteps::new(),
            sink: &mut sink,
            cancel,
        },
    )?;
    Ok(record.outcome == Outcome::Succeeded)
}

/// y / n / d (show the diffs again) on the terminal. Anything but y or yes declines; closed input
/// leaves the run waiting.
struct TtyApprover {
    prompting: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Approver for TtyApprover {
    fn decide(&mut self, batch: &ProposalBatch, _: &CancelToken) -> Decision {
        self.prompting.store(true, Ordering::SeqCst); // Ctrl+C at the prompt exits at once
        let stdin = std::io::stdin();
        let mut stdin = stdin.lock();
        let decision = loop {
            eprint!(
                "Write these {} file(s)? [y/N/d=show diffs] ",
                batch.files.len()
            );
            let _ = std::io::stderr().flush();
            let mut line = String::new();
            if stdin.read_line(&mut line).unwrap_or(0) == 0 {
                break Decision::Pending;
            }
            match line.trim().to_lowercase().as_str() {
                "y" | "yes" => break Decision::Approve,
                "d" | "diff" => {
                    for f in &batch.files {
                        println!("{}\n{}", f.path, f.diff);
                    }
                }
                _ => break Decision::Reject,
            }
        };
        self.prompting.store(false, Ordering::SeqCst);
        decision
    }
}

/// One JSON line per batch on stdin: `{"decision":"approve"}` or `"reject"`. A line naming another
/// `batch` number is ignored; end of input or anything else leaves the run waiting.
struct JsonApprover;

impl Approver for JsonApprover {
    fn decide(&mut self, batch: &ProposalBatch, _: &CancelToken) -> Decision {
        let stdin = std::io::stdin();
        let mut line = String::new();
        loop {
            line.clear();
            if stdin.lock().read_line(&mut line).unwrap_or(0) == 0 {
                return Decision::Pending;
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
                return Decision::Pending;
            };
            if v.get("batch")
                .and_then(|b| b.as_u64())
                .is_some_and(|b| b != u64::from(batch.batch))
            {
                continue;
            }
            return match v.get("decision").and_then(|d| d.as_str()) {
                Some("approve") => Decision::Approve,
                Some("reject") => Decision::Reject,
                _ => Decision::Pending,
            };
        }
    }
}

fn print_event(e: &AutopilotEvent) {
    match e {
        AutopilotEvent::Started {
            prompt,
            provider,
            model,
            approve_all,
            pdk,
            ..
        } => {
            match prompt {
                Some(p) => println!("build: {p}"),
                None => println!("build: the project's own files"),
            }
            if !provider.is_empty() {
                println!("model: {provider} / {model}");
            }
            if let Some(p) = pdk {
                println!("pdk: {p}");
            }
            if *approve_all {
                println!("approvals: automatic (--approve-all)");
            }
        }
        AutopilotEvent::StepStarted { step, attempt } => {
            let again = if *attempt > 1 {
                format!(" (run {attempt})")
            } else {
                String::new()
            };
            println!("> {}{again}", step.name());
        }
        AutopilotEvent::StepFinished {
            step,
            ok,
            skipped,
            summary,
            ..
        } => {
            let status = if *skipped {
                "skipped"
            } else if *ok {
                "ok"
            } else {
                "FAILED"
            };
            println!("  {} {status}: {summary}", step.name());
        }
        AutopilotEvent::ModelRequest {
            purpose, attempt, ..
        } => {
            println!("> asking the model ({purpose:?}, try {attempt})");
        }
        AutopilotEvent::ModelActivity { activity } => match activity {
            ModelActivity::Text { text } => {
                print!("{text}");
                let _ = std::io::Write::flush(&mut std::io::stdout());
            }
            ModelActivity::ToolCall { name, input, .. } => {
                let path = input.get("path").and_then(|p| p.as_str()).unwrap_or("");
                println!("\n  [{name}] {path}");
            }
            ModelActivity::ToolResult { .. } => {}
        },
        AutopilotEvent::ModelResponse {
            input_tokens,
            output_tokens,
            files,
            rejected,
            note,
            duration_ms,
        } => {
            println!();
            println!(
                "  model answered in {:.1}s: {files} file(s), {input_tokens} tokens in, {output_tokens} out",
                *duration_ms as f64 / 1000.0
            );
            println!("  ({note})");
            for r in rejected {
                println!("  refused: {r}");
            }
        }
        AutopilotEvent::ProposalBatch(b) => {
            println!("proposal {}: {} file(s)", b.batch, b.files.len());
            for f in &b.files {
                let kind = if f.new_file { "new" } else { "change" };
                println!("  {kind}: {}  ({})", f.path, f.rationale);
            }
        }
        AutopilotEvent::Approval {
            decision,
            automatic,
            ..
        } => {
            let how = if *automatic { " (automatic)" } else { "" };
            println!("  decision: {decision:?}{how}");
        }
        AutopilotEvent::RepairAttempt { step, n, of } => {
            println!("> repair {} ({n} of {of})", step.name());
        }
        AutopilotEvent::Stopped { message, .. } => println!("stopped: {message}"),
        AutopilotEvent::Finished {
            report,
            report_paths,
            ..
        } => {
            println!("\n{report}");
            for p in report_paths {
                println!("  {p}");
            }
        }
    }
}
