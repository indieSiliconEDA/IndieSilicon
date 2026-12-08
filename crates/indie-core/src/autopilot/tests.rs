//! Engine tests with a scripted author, scripted step runners and recording approvers. No tool,
//! no model and no network is involved.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;

use indie_exec::NativeBackend;
use indie_project::Project;
use indie_toolhost::ProposedEdit;
use indie_tools::{Diagnostic, Severity};

use super::*;
use crate::Workspace;

// ---- fixtures ----

fn project(root: &Path, pdk: Option<&str>, extra: &str) -> Workspace {
    indie_project::templates::create(root, "demo", "blank").unwrap();
    // An RTL-only project: the autopilot writes the testbench itself.
    std::fs::remove_dir_all(root.join("tb")).unwrap();
    let mut toml = "[project]\nname = \"demo\"\ntop = \"uart_tx\"\n".to_string();
    if let Some(p) = pdk {
        // A project that runs the flow has a clock too.
        toml.push_str(&format!(
            "[pdk]\nname = \"{p}\"\n[constraints]\nclock_port = \"clk\"\nclock_period_ns = 10.0\n"
        ));
    }
    toml.push_str(extra);
    std::fs::write(root.join("indie.toml"), toml).unwrap();
    let tc = indie_exec::Toolchain::new(
        Arc::new(NativeBackend::with_search_dirs(vec![])),
        None,
        Default::default(),
    );
    Workspace::with_toolchain(Project::load(root).unwrap(), tc)
}

fn forged(path: &str, content: &str) -> ProposedEdit {
    // The engine rebuilds the diff and hash itself; what the author says is not trusted.
    ProposedEdit {
        path: path.to_string(),
        original_sha256: Some("forged".into()),
        new_content: content.to_string(),
        unified_diff: "forged diff".into(),
        rationale: "because".into(),
    }
}

fn reply(edits: Vec<ProposedEdit>) -> Result<ModelReply, AuthorError> {
    Ok(ModelReply {
        edits,
        input_tokens: 100,
        output_tokens: 50,
        note: "called propose_edit".into(),
    })
}

fn first_files(v: &str) -> Vec<ProposedEdit> {
    vec![
        forged(
            "rtl/uart_tx.v",
            &format!("module uart_tx; // {v}\nendmodule\n"),
        ),
        forged("tb/tb_uart_tx.v", "module tb_uart_tx; endmodule\n"),
    ]
}

#[derive(Default)]
struct ScriptAuthor {
    replies: VecDeque<Result<ModelReply, AuthorError>>,
    tasks: Vec<ModelTask>,
    cancel_on_call: bool,
    /// Sent live before each reply.
    say: Option<&'static str>,
}

impl ScriptAuthor {
    fn with(replies: Vec<Result<ModelReply, AuthorError>>) -> Self {
        Self {
            replies: replies.into(),
            ..Default::default()
        }
    }
}

impl Author for ScriptAuthor {
    fn author(
        &mut self,
        task: &ModelTask,
        cancel: &CancelToken,
        live: &mut dyn FnMut(ModelActivity),
    ) -> Result<ModelReply, AuthorError> {
        self.tasks.push(task.clone());
        if let Some(text) = self.say {
            live(ModelActivity::Text { text: text.into() });
        }
        if self.cancel_on_call {
            cancel.cancel();
            return Err(AuthorError::Cancelled);
        }
        self.replies
            .pop_front()
            .unwrap_or(Err(AuthorError::Failed("script ran out".into())))
    }
}

type Script = Box<dyn Fn(Step, u32) -> anyhow::Result<StepOutcome>>;

/// Calls `script(step, nth run of this step)`.
struct FakeRunner {
    script: Script,
    runs: RefCell<Vec<(Step, u32, bool)>>,
}

impl FakeRunner {
    fn new(script: impl Fn(Step, u32) -> anyhow::Result<StepOutcome> + 'static) -> Self {
        Self {
            script: Box::new(script),
            runs: RefCell::new(Vec::new()),
        }
    }
    fn all_ok() -> Self {
        Self::new(|s, _| Ok(pass(s)))
    }
    fn steps(&self) -> Vec<Step> {
        self.runs.borrow().iter().map(|r| r.0).collect()
    }
}

impl StepRunner for FakeRunner {
    fn run(&self, step: Step, _: &Workspace, cx: &StepContext<'_>) -> anyhow::Result<StepOutcome> {
        let n = self.runs.borrow().iter().filter(|r| r.0 == step).count() as u32 + 1;
        self.runs.borrow_mut().push((step, n, cx.optional));
        (self.script)(step, n)
    }
}

fn pass(step: Step) -> StepOutcome {
    StepOutcome {
        ok: true,
        summary: format!("{} ok", step.name()),
        signoff: (step == Step::Signoff).then_some(SignoffInfo { ready: true }),
        ..Default::default()
    }
}

fn fail(step: Step, msg: &str) -> StepOutcome {
    StepOutcome {
        ok: false,
        summary: format!("{} failed", step.name()),
        diagnostics: vec![Diagnostic::new(Severity::Error, "fake", msg)],
        log_tail: "FAIL: tb_uart_tx".into(),
        ..Default::default()
    }
}

struct Approvals(Vec<Decision>, usize);
impl Approver for Approvals {
    fn decide(&mut self, _: &ProposalBatch, _: &CancelToken) -> Decision {
        self.1 += 1;
        self.0.get(self.1 - 1).copied().unwrap_or(Decision::Reject)
    }
}

struct Out {
    record: AutopilotRecord,
    events: Vec<AutopilotEvent>,
}

impl Out {
    fn types(&self) -> Vec<String> {
        self.events
            .iter()
            .map(|e| {
                serde_json::to_value(e).unwrap()["type"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect()
    }
    fn json(&self) -> String {
        serde_json::to_string(&(&self.events, &self.record))
            .unwrap()
            .to_lowercase()
    }
}

fn go(
    ws: &mut Workspace,
    req: &Request,
    budget: &Budget,
    author: Option<&mut dyn Author>,
    approver: &mut dyn Approver,
    runner: &dyn StepRunner,
) -> Out {
    let mut events = Vec::new();
    let mut sink = |e: &AutopilotEvent| events.push(e.clone());
    // Re-coerce so the trait-object lifetime can shrink to this call.
    #[allow(clippy::manual_map)]
    let author = match author {
        Some(a) => Some(a as &mut dyn Author),
        None => None,
    };
    let record = run(
        ws,
        req,
        budget,
        Io {
            author,
            approver,
            runner,
            sink: &mut sink,
            cancel: CancelToken::new(),
        },
    )
    .unwrap();
    Out { record, events }
}

fn build_req() -> Request {
    Request::new(Some("build me a UART transmitter".into()))
}

// ---- tests ----

#[test]
fn happy_path_writes_files_after_approval_then_runs_every_step() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(&tmp.path().join("p"), Some("sky130A"), "");
    let mut author = ScriptAuthor::with(vec![reply(first_files("v1"))]);
    let runner = FakeRunner::all_ok();
    let mut req = build_req();
    req.approve_all = true;
    let out = go(
        &mut ws,
        &req,
        &Budget::default(),
        Some(&mut author),
        &mut ApproveAll,
        &runner,
    );

    assert_eq!(out.record.outcome, Outcome::Succeeded);
    assert_eq!(
        out.types()[..5],
        [
            "started",
            "model_request",
            "model_response",
            "proposal_batch",
            "approval"
        ]
    );
    assert_eq!(out.types().last().unwrap(), "finished");
    assert_eq!(
        runner.steps(),
        [
            Step::Lint,
            Step::Sim,
            Step::Synth,
            Step::Flow,
            Step::Signoff
        ]
    );
    // formal had no assertions: skipped, not failed
    assert!(
        out.record
            .steps
            .iter()
            .any(|s| s.step == Step::Formal && s.skipped)
    );
    // the engine proposed [sim] in the same batch as the model's files
    let batch = out.events.iter().find_map(|e| match e {
        AutopilotEvent::ProposalBatch(b) => Some(b.clone()),
        _ => None,
    });
    let paths: Vec<_> = batch.unwrap().files.into_iter().map(|f| f.path).collect();
    assert_eq!(paths, ["rtl/uart_tx.v", "tb/tb_uart_tx.v", "indie.toml"]);
    let root = ws.project.root();
    assert!(root.join("rtl/uart_tx.v").is_file() && root.join("tb/tb_uart_tx.v").is_file());
    assert!(
        std::fs::read_to_string(root.join("indie.toml"))
            .unwrap()
            .contains("top = \"tb_uart_tx\"")
    );
    assert!(
        ws.project.manifest.sim.is_some(),
        "the project was reloaded"
    );
    // the model names the design itself, one file per module
    assert!(
        author.tasks[0].prompt.contains("rtl/<name>.v")
            && author.tasks[0].prompt.contains("tb_<name>")
            && author.tasks[0].prompt.contains("each in its own file")
    );
    // run record
    assert!(out.record.approve_all && out.record.approvals[0].automatic);
    let dir = root.join("runs/autopilot");
    let latest = std::fs::read_to_string(dir.join("latest")).unwrap();
    let rec: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join(latest.trim()).join("autopilot.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(rec["outcome"], "succeeded");
    assert!(dir.join(latest.trim()).join("run.json").is_file());
}

#[test]
fn nothing_is_written_without_approval() {
    for (decision, outcome) in [
        (Decision::Pending, Outcome::WaitingForApproval),
        (Decision::Reject, Outcome::Rejected),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let mut ws = project(&tmp.path().join("p"), None, "");
        let mut author = ScriptAuthor::with(vec![reply(first_files("v1"))]);
        let runner = FakeRunner::all_ok();
        let mut approver = Approvals(vec![decision], 0);
        let out = go(
            &mut ws,
            &build_req(),
            &Budget::default(),
            Some(&mut author),
            &mut approver,
            &runner,
        );
        assert_eq!(out.record.outcome, outcome);
        assert!(
            runner.steps().is_empty(),
            "no step runs before the files are approved"
        );
        assert!(!ws.project.root().join("rtl/uart_tx.v").exists());
        assert!(!ws.project.root().join("tb").exists());
        assert!(
            std::fs::read_to_string(ws.project.root().join("indie.toml"))
                .unwrap()
                .find("[sim]")
                .is_none()
        );
    }
}

#[test]
fn no_approver_stops_as_waiting_for_approval_with_the_batch_in_the_stream() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(&tmp.path().join("p"), None, "");
    let mut author = ScriptAuthor::with(vec![reply(first_files("v1"))]);
    let out = go(
        &mut ws,
        &build_req(),
        &Budget::default(),
        Some(&mut author),
        &mut NoApprover,
        &FakeRunner::all_ok(),
    );
    assert_eq!(out.record.outcome, Outcome::WaitingForApproval);
    assert!(out.types().contains(&"proposal_batch".to_string()));
    assert!(!out.record.approve_all);
}

#[test]
fn a_failing_sim_is_repaired_and_the_pipeline_restarts_at_lint() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(&tmp.path().join("p"), None, "");
    let mut author = ScriptAuthor::with(vec![
        reply(first_files("buggy")),
        reply(vec![forged(
            "rtl/uart_tx.v",
            "module uart_tx; // fixed\nendmodule\n",
        )]),
    ]);
    let runner = FakeRunner::new(|s, n| {
        Ok(if s == Step::Sim && n == 1 {
            fail(s, "tx stuck high at 100 ns")
        } else {
            pass(s)
        })
    });
    let out = go(
        &mut ws,
        &build_req(),
        &Budget::default(),
        Some(&mut author),
        &mut ApproveAll,
        &runner,
    );
    assert_eq!(out.record.outcome, Outcome::Succeeded);
    assert_eq!(
        runner.steps(),
        [Step::Lint, Step::Sim, Step::Lint, Step::Sim, Step::Synth]
    );
    assert!(out.types().contains(&"repair_attempt".to_string()));
    // the repair prompt carries the structured diagnostics and the current file
    let p = &author.tasks[1].prompt;
    assert!(
        p.contains("tx stuck high") && p.contains("rtl/uart_tx.v") && p.contains("buggy"),
        "{p}"
    );
    // ... and only the files the model wrote, not the template's placeholders beside them.
    assert!(ws.project.root().join("rtl/top.sv").is_file());
    assert!(
        !p.contains("=== tb/tb_top.v") && !p.contains("=== rtl/top.sv"),
        "{p}"
    );
    assert_eq!(author.tasks[1].purpose, Purpose::Repair);
    assert!(
        std::fs::read_to_string(ws.project.root().join("rtl/uart_tx.v"))
            .unwrap()
            .contains("fixed")
    );
    assert_eq!(out.record.approvals.len(), 2);
}

#[test]
fn repair_stops_at_the_retry_limit_and_reports_what_was_tried() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(&tmp.path().join("p"), None, "");
    let mut replies = vec![reply(first_files("v1"))];
    for i in 0..5 {
        replies.push(reply(vec![forged(
            "rtl/uart_tx.v",
            &format!("module uart_tx; // try {i}\nendmodule\n"),
        )]));
    }
    let mut author = ScriptAuthor::with(replies);
    let runner = FakeRunner::new(|s, _| {
        Ok(if s == Step::Sim {
            fail(s, "still wrong")
        } else {
            pass(s)
        })
    });
    let budget = Budget {
        max_repairs: 2,
        ..Budget::default()
    };
    let out = go(
        &mut ws,
        &build_req(),
        &budget,
        Some(&mut author),
        &mut ApproveAll,
        &runner,
    );
    assert_eq!(out.record.outcome, Outcome::Failed);
    assert_eq!(
        out.record.stop.as_ref().unwrap().reason,
        StopReason::RepairLimit
    );
    assert_eq!(
        author.tasks.len(),
        3,
        "one write and two repairs, never more"
    );
    assert!(
        out.record.report.contains("sim") && out.record.report.contains("still wrong"),
        "{}",
        out.record.report
    );
    assert!(out.record.report.contains("sim x2"));
    assert_eq!(out.types().last().unwrap(), "finished");
}

#[test]
fn budgets_stop_the_run() {
    // steps
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(&tmp.path().join("p"), None, "");
    let mut author = ScriptAuthor::with(vec![reply(first_files("v1"))]);
    let budget = Budget {
        max_steps: 1,
        ..Budget::default()
    };
    let out = go(
        &mut ws,
        &build_req(),
        &budget,
        Some(&mut author),
        &mut ApproveAll,
        &FakeRunner::all_ok(),
    );
    assert_eq!(out.record.outcome, Outcome::BudgetExhausted);
    assert_eq!(
        out.record.stop.as_ref().unwrap().reason,
        StopReason::MaxSteps
    );

    // tokens: the write call used 150, the repair call is refused
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(&tmp.path().join("p"), None, "");
    let mut author = ScriptAuthor::with(vec![reply(first_files("v1")), reply(first_files("v2"))]);
    let runner = FakeRunner::new(|s, _| {
        Ok(if s == Step::Sim {
            fail(s, "bad")
        } else {
            pass(s)
        })
    });
    let budget = Budget {
        max_tokens: 100,
        ..Budget::default()
    };
    let out = go(
        &mut ws,
        &build_req(),
        &budget,
        Some(&mut author),
        &mut ApproveAll,
        &runner,
    );
    assert_eq!(
        out.record.stop.as_ref().unwrap().reason,
        StopReason::MaxTokens
    );
    assert_eq!(author.tasks.len(), 1);

    // model time
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(&tmp.path().join("p"), None, "");
    let mut author = ScriptAuthor::with(vec![Err(AuthorError::TimedOut)]);
    let out = go(
        &mut ws,
        &build_req(),
        &Budget::default(),
        Some(&mut author),
        &mut ApproveAll,
        &FakeRunner::all_ok(),
    );
    assert_eq!(
        out.record.stop.as_ref().unwrap().reason,
        StopReason::MaxModelTime
    );
    assert!(author.tasks[0].deadline <= Duration::from_secs(20 * 60));
}

#[test]
fn defaults_come_from_the_agent_section() {
    let d = Budget::from_section(None);
    assert_eq!(
        (d.max_steps, d.max_repairs, d.max_model_secs),
        (30, 3, 1200)
    );
    let s = indie_project::AgentSection {
        autopilot_max_repairs: Some(1),
        autopilot_max_minutes: Some(2),
        ..Default::default()
    };
    let b = Budget::from_section(Some(&s));
    assert_eq!((b.max_repairs, b.max_model_secs, b.max_steps), (1, 120, 30));
}

#[test]
fn cancel_mid_step_and_mid_model_call_stop_the_run() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(&tmp.path().join("p"), None, "");
    let mut author = ScriptAuthor::with(vec![reply(first_files("v1"))]);
    let cancel = CancelToken::new();
    let c = cancel.clone();
    // the runner cancels while "running" sim, as ctrl-c would, and then reports failure
    let runner = FakeRunner::new(move |s, _| {
        if s == Step::Sim {
            c.cancel();
            return Ok(fail(s, "killed"));
        }
        Ok(pass(s))
    });
    let mut events = Vec::new();
    let mut sink = |e: &AutopilotEvent| events.push(e.clone());
    let record = run(
        &mut ws,
        &build_req(),
        &Budget::default(),
        Io {
            author: Some(&mut author),
            approver: &mut ApproveAll,
            runner: &runner,
            sink: &mut sink,
            cancel,
        },
    )
    .unwrap();
    assert_eq!(record.outcome, Outcome::Cancelled);
    assert_eq!(author.tasks.len(), 1, "a cancelled step is not 'repaired'");

    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(&tmp.path().join("p"), None, "");
    let mut author = ScriptAuthor {
        cancel_on_call: true,
        ..Default::default()
    };
    let out = go(
        &mut ws,
        &build_req(),
        &Budget::default(),
        Some(&mut author),
        &mut ApproveAll,
        &FakeRunner::all_ok(),
    );
    assert_eq!(out.record.outcome, Outcome::Cancelled);
}

#[test]
fn existing_rtl_mode_never_calls_the_model_unless_repair_is_on() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(&tmp.path().join("p"), None, "");
    let runner = FakeRunner::new(|s, _| {
        Ok(if s == Step::Lint {
            fail(s, "syntax error")
        } else {
            pass(s)
        })
    });
    let mut author = ScriptAuthor::with(vec![reply(first_files("v1"))]);
    let out = go(
        &mut ws,
        &Request::new(None),
        &Budget::default(),
        Some(&mut author),
        &mut ApproveAll,
        &runner,
    );
    assert_eq!(out.record.outcome, Outcome::Failed);
    assert!(author.tasks.is_empty());
    assert!(
        out.record
            .stop
            .as_ref()
            .unwrap()
            .message
            .contains("--repair")
    );
    assert!(out.record.prompt.is_none() && out.record.model_calls.is_empty());

    // all green: no model, no author needed at all
    let out = go(
        &mut ws,
        &Request::new(None),
        &Budget::default(),
        None,
        &mut ApproveAll,
        &FakeRunner::all_ok(),
    );
    assert_eq!(out.record.outcome, Outcome::Succeeded);

    // with --repair the model is asked, and its files still need approval
    let runner = FakeRunner::new(|s, n| {
        Ok(if s == Step::Lint && n == 1 {
            fail(s, "syntax error")
        } else {
            pass(s)
        })
    });
    let mut author = ScriptAuthor::with(vec![reply(vec![forged(
        "rtl/uart_tx.v",
        "module uart_tx;\nendmodule\n",
    )])]);
    let mut req = Request::new(None);
    req.repair = true;
    let mut approver = Approvals(vec![Decision::Reject], 0);
    let out = go(
        &mut ws,
        &req,
        &Budget::default(),
        Some(&mut author),
        &mut approver,
        &runner,
    );
    assert_eq!(out.record.outcome, Outcome::Rejected);
    assert_eq!(author.tasks.len(), 1);
    assert!(!ws.project.root().join("rtl/uart_tx.v").exists());
}

#[test]
fn a_step_that_cannot_run_stops_without_asking_the_model() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(&tmp.path().join("p"), None, "");
    let mut author = ScriptAuthor::with(vec![reply(first_files("v1"))]);
    let runner = FakeRunner::new(|s, _| {
        if s == Step::Lint {
            Err(anyhow::anyhow!("no lint tool found"))
        } else {
            Ok(pass(s))
        }
    });
    let out = go(
        &mut ws,
        &build_req(),
        &Budget::default(),
        Some(&mut author),
        &mut ApproveAll,
        &runner,
    );
    assert_eq!(
        out.record.stop.as_ref().unwrap().reason,
        StopReason::StepError
    );
    assert_eq!(author.tasks.len(), 1, "only the write call");
    assert!(out.record.report.contains("no lint tool found"));
}

#[test]
fn model_supplied_paths_are_contained_and_rebuilt() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(&tmp.path().join("p"), None, "");
    let abs = if cfg!(windows) {
        "C:/Windows/evil.v"
    } else {
        "/tmp/evil.v"
    };
    let mut edits = vec![
        forged("../evil.v", "x"),
        forged(abs, "x"),
        forged("runs/sim/x.v", "x"),
        forged(".git/hooks/x.v", "x"),
        forged("rtl/notes.txt", "x"),
        forged("rtl/../../evil2.v", "x"),
    ];
    edits.extend(first_files("v1"));
    let mut author = ScriptAuthor::with(vec![reply(edits)]);
    let out = go(
        &mut ws,
        &build_req(),
        &Budget::default(),
        Some(&mut author),
        &mut ApproveAll,
        &FakeRunner::all_ok(),
    );
    let resp = out.events.iter().find_map(|e| match e {
        AutopilotEvent::ModelResponse {
            rejected, files, ..
        } => Some((rejected.clone(), *files)),
        _ => None,
    });
    let (rejected, files) = resp.unwrap();
    assert_eq!((rejected.len(), files), (6, 2), "{rejected:?}");
    assert!(!tmp.path().join("evil.v").exists() && !tmp.path().join("p/evil.v").exists());
    assert!(!tmp.path().join("evil2.v").exists());
    // the diff shown to the person is the engine's, not the author's
    let diff = out.events.iter().find_map(|e| match e {
        AutopilotEvent::ProposalBatch(b) => Some(b.files[0].diff.clone()),
        _ => None,
    });
    assert!(diff.unwrap().contains("+module uart_tx"));

    // only forged paths: the approver is never asked and the run ends after the tries
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(&tmp.path().join("p"), None, "");
    let bad = || reply(vec![forged("../evil.v", "x")]);
    let mut author = ScriptAuthor::with(vec![bad(), bad(), bad(), bad(), bad()]);
    let mut approver = Approvals(vec![Decision::Approve], 0);
    let out = go(
        &mut ws,
        &build_req(),
        &Budget::default(),
        Some(&mut author),
        &mut approver,
        &FakeRunner::all_ok(),
    );
    assert_eq!(approver.1, 0);
    assert_eq!(
        out.record.stop.as_ref().unwrap().reason,
        StopReason::NoProposal
    );
    assert_eq!(author.tasks.len(), 4, "max_repairs + 1 tries");
    assert!(author.tasks[1].prompt.contains("propose_edit now"));
}

#[test]
fn formal_runs_only_with_assertions_or_when_enabled() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(&tmp.path().join("p"), None, "");
    let sim = "\n[sim]\ntestbench = [\"tb/*.v\"]\ntop = \"tb\"\n";
    let _ = sim;
    std::fs::write(
        ws.project.root().join("rtl/uart_tx.v"),
        "module uart_tx; endmodule\n",
    )
    .unwrap();
    let runner = FakeRunner::all_ok();
    go(
        &mut ws,
        &Request::new(None),
        &Budget::default(),
        None,
        &mut ApproveAll,
        &runner,
    );
    assert!(!runner.steps().contains(&Step::Formal));

    std::fs::write(
        ws.project.root().join("rtl/uart_tx.v"),
        "module uart_tx(input clk, input a);\n  // assert (nope)\n  assert property (@(posedge clk) a);\nendmodule\n",
    )
    .unwrap();
    assert!(has_assertions(&ws));
    let runner = FakeRunner::all_ok();
    go(
        &mut ws,
        &Request::new(None),
        &Budget::default(),
        None,
        &mut ApproveAll,
        &runner,
    );
    assert!(
        runner
            .runs
            .borrow()
            .iter()
            .any(|r| r.0 == Step::Formal && r.2),
        "auto formal is optional"
    );

    let mut req = Request::new(None);
    req.formal = Some(false);
    let runner = FakeRunner::all_ok();
    go(
        &mut ws,
        &req,
        &Budget::default(),
        None,
        &mut ApproveAll,
        &runner,
    );
    assert!(!runner.steps().contains(&Step::Formal));

    std::fs::write(
        ws.project.root().join("rtl/uart_tx.v"),
        "module uart_tx; endmodule\n",
    )
    .unwrap();
    assert!(!has_assertions(&ws));
    req.formal = Some(true);
    let runner = FakeRunner::all_ok();
    go(
        &mut ws,
        &req,
        &Budget::default(),
        None,
        &mut ApproveAll,
        &runner,
    );
    assert!(
        runner
            .runs
            .borrow()
            .iter()
            .any(|r| r.0 == Step::Formal && !r.2)
    );
}

#[test]
fn until_stops_the_pipeline_early() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(
        &tmp.path().join("p"),
        Some("sky130A"),
        "\n[sim]\ntestbench = [\"tb/*.v\"]\ntop = \"tb\"\n",
    );
    let mut req = Request::new(None);
    req.until = Step::Sim;
    let runner = FakeRunner::all_ok();
    let out = go(
        &mut ws,
        &req,
        &Budget::default(),
        None,
        &mut ApproveAll,
        &runner,
    );
    assert_eq!(runner.steps(), [Step::Lint, Step::Sim]);
    assert!(out.record.next_step.is_none());
}

fn signoff_run(pdk: &str, ready: bool, signoff_ok: bool) -> Out {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(
        &tmp.path().join("p"),
        Some(pdk),
        "\n[sim]\ntestbench = [\"tb/*.v\"]\ntop = \"tb\"\n",
    );
    let runner = FakeRunner::new(move |s, _| {
        let mut o = pass(s);
        if s == Step::Signoff {
            o.ok = signoff_ok;
            o.signoff = Some(SignoffInfo { ready });
        }
        Ok(o)
    });
    let mut author = ScriptAuthor::default();
    go(
        &mut ws,
        &Request::new(None),
        &Budget::default(),
        Some(&mut author),
        &mut ApproveAll,
        &runner,
    )
}

#[test]
fn a_learning_pdk_never_sees_tapeout_or_manufacturing_wording() {
    for pdk in ["asap7", "nangate45", "gt2n", "osu025"] {
        // even a runner that claims "ready" must not change what is said
        let out = signoff_run(pdk, true, true);
        assert_eq!(out.record.outcome, Outcome::Succeeded);
        let all = out.json();
        assert!(
            !all.contains("tapeout") && !all.contains("manufacturing"),
            "{pdk}: {all}"
        );
        assert!(
            out.record
                .report
                .contains("Predictive PDK, not manufacturable"),
            "{pdk}"
        );
        assert!(out.record.next_step.is_none());
    }
    // and the text the model is given
    assert!(!SYSTEM_PROMPT.to_lowercase().contains("tapeout"));
    assert!(!SYSTEM_PROMPT.to_lowercase().contains("manufactur"));
}

#[test]
fn a_fab_pdk_offers_packaging_only_after_a_ready_signoff() {
    let out = signoff_run("sky130A", true, true);
    let next = out.record.next_step.clone().unwrap();
    assert!(next.command.contains("indie tapeout") && next.command.contains("--package-only"));
    assert!(matches!(
        out.events.last(),
        Some(AutopilotEvent::Finished {
            next_step: Some(_),
            ..
        })
    ));

    for (ready, ok) in [(false, true), (true, false), (false, false)] {
        let out = signoff_run("sky130A", ready, ok);
        assert!(out.record.next_step.is_none(), "ready={ready} ok={ok}");
        assert!(!out.json().contains("tapeout"));
    }
}

#[test]
fn flow_and_signoff_failures_are_not_handed_to_the_model() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(
        &tmp.path().join("p"),
        Some("sky130A"),
        "\n[sim]\ntestbench = [\"tb/*.v\"]\ntop = \"tb\"\n",
    );
    let runner = FakeRunner::new(|s, _| {
        Ok(if s == Step::Flow {
            fail(s, "placement failed")
        } else {
            pass(s)
        })
    });
    let mut req = Request::new(None);
    req.repair = true;
    let mut author = ScriptAuthor::default();
    let out = go(
        &mut ws,
        &req,
        &Budget::default(),
        Some(&mut author),
        &mut ApproveAll,
        &runner,
    );
    assert_eq!(
        out.record.stop.as_ref().unwrap().reason,
        StopReason::StepFailed
    );
    assert!(author.tasks.is_empty());
    assert!(out.record.report.contains("placement failed"));
}

#[test]
fn the_event_json_matches_the_fixture() {
    let events = vec![
        AutopilotEvent::Started {
            run_id: "20261201-120000".into(),
            prompt: Some("build me a UART transmitter".into()),
            provider: "local".into(),
            model: "qwen2.5-coder:3b".into(),
            approve_all: false,
            pdk: Some("sky130A".into()),
            pdk_kind: Some(crate::status::PdkKind::Fab),
            steps: vec![Step::Lint, Step::Sim],
            budget: Budget::default(),
        },
        AutopilotEvent::StepStarted {
            step: Step::Lint,
            attempt: 1,
        },
        AutopilotEvent::StepFinished {
            step: Step::Lint,
            ok: true,
            skipped: false,
            summary: "0 errors".into(),
            run_dir: Some("runs/lint/20261201-120001".into()),
            duration_ms: 120,
        },
        AutopilotEvent::ModelRequest {
            purpose: Purpose::Repair,
            step: Some(Step::Sim),
            attempt: 1,
        },
        AutopilotEvent::ModelActivity {
            activity: ModelActivity::ToolCall {
                id: "t1".into(),
                name: "propose_edit".into(),
                input: serde_json::json!({"path": "rtl/uart_tx.v"}),
            },
        },
        AutopilotEvent::ModelResponse {
            input_tokens: 900,
            output_tokens: 300,
            files: 1,
            rejected: vec!["../x.v: path escapes the project root".into()],
            note: "called propose_edit x2".into(),
            duration_ms: 4000,
        },
        AutopilotEvent::ProposalBatch(ProposalBatch {
            batch: 1,
            purpose: Purpose::Write,
            step: None,
            files: vec![ProposalFile {
                path: "rtl/uart_tx.v".into(),
                new_file: true,
                rationale: "the design".into(),
                diff: "--- /dev/null\n+++ b/rtl/uart_tx.v\n+module uart_tx;\n".into(),
            }],
        }),
        AutopilotEvent::Approval {
            batch: 1,
            decision: Decision::Approve,
            automatic: false,
        },
        AutopilotEvent::RepairAttempt {
            step: Step::Sim,
            n: 1,
            of: 3,
        },
        AutopilotEvent::Stopped {
            reason: StopReason::RepairLimit,
            step: Some(Step::Sim),
            message: "sim still fails".into(),
        },
        AutopilotEvent::Finished {
            outcome: Outcome::Failed,
            report: "Autopilot stopped".into(),
            report_paths: vec!["runs/autopilot/20261201-120000/autopilot.json".into()],
            next_step: None,
        },
    ];
    let got = serde_json::to_value(&events).unwrap();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/autopilot/fixtures/events.json");
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(&path, serde_json::to_string_pretty(&got).unwrap() + "\n").unwrap();
    }
    let want: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        got, want,
        "run with UPDATE_FIXTURES=1 only for a deliberate schema change"
    );
    let back: Vec<AutopilotEvent> = serde_json::from_value(want).unwrap();
    assert_eq!(back, events);
}

#[test]
fn live_model_activity_streams_between_request_and_response_and_is_not_recorded() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(&tmp.path().join("p"), None, "");
    let mut author = ScriptAuthor::with(vec![reply(first_files("v1"))]);
    author.say = Some("Writing a UART transmitter");
    let out = go(
        &mut ws,
        &build_req(),
        &Budget::default(),
        Some(&mut author),
        &mut ApproveAll,
        &FakeRunner::all_ok(),
    );
    assert_eq!(
        out.types()[1..4],
        ["model_request", "model_activity", "model_response"]
    );
    let record = serde_json::to_string(&out.record).unwrap();
    assert!(!record.contains("Writing a UART"), "{record}");
}

// ---- naming: the model names the design, indie.toml follows ----

#[test]
fn a_multi_module_design_is_named_from_its_files_and_indie_toml_follows() {
    let tmp = tempfile::tempdir().unwrap();
    // The blank template's names, with [sim] already there.
    let mut ws = project(
        &tmp.path().join("p"),
        None,
        "\n[sim]\nsimulator = \"icarus\" # the simulator\ntestbench = [\"tb/**/*.v\"]\ntop = \"tb_top\"\n",
    );
    std::fs::write(
        ws.project.root().join("indie.toml"),
        std::fs::read_to_string(ws.project.root().join("indie.toml"))
            .unwrap()
            .replace("top = \"uart_tx\"", "top = \"top\" # the design"),
    )
    .unwrap();
    let files = vec![
        forged(
            "rtl/cpu.v",
            "module cpu(input clk);\n  alu u_alu();\n  regfile u_rf();\nendmodule\n",
        ),
        forged("rtl/alu.v", "module alu; endmodule\n"),
        forged("rtl/regfile.v", "module regfile; endmodule\n"),
        forged(
            "tb/tb_cpu.v",
            "module tb_cpu; cpu dut(.clk(1'b0)); endmodule\n",
        ),
    ];
    let mut author = ScriptAuthor::with(vec![reply(files)]);
    let mut req = build_req();
    req.approve_all = true;
    let out = go(
        &mut ws,
        &req,
        &Budget::default(),
        Some(&mut author),
        &mut ApproveAll,
        &FakeRunner::all_ok(),
    );

    assert_eq!(out.record.outcome, Outcome::Succeeded);
    let batch = out.events.iter().find_map(|e| match e {
        AutopilotEvent::ProposalBatch(b) => Some(b.clone()),
        _ => None,
    });
    let paths: Vec<_> = batch.unwrap().files.into_iter().map(|f| f.path).collect();
    assert_eq!(
        paths,
        [
            "rtl/cpu.v",
            "rtl/alu.v",
            "rtl/regfile.v",
            "tb/tb_cpu.v",
            "indie.toml"
        ]
    );
    let toml = std::fs::read_to_string(ws.project.root().join("indie.toml")).unwrap();
    assert!(toml.contains("top = \"cpu\" # the design"), "{toml}");
    assert!(
        toml.contains("top = \"tb_cpu\"")
            && toml.contains("simulator = \"icarus\" # the simulator"),
        "{toml}"
    );
    assert_eq!(
        ws.project.manifest.project.top, "cpu",
        "the project was reloaded"
    );
}

#[test]
fn names_that_do_not_match_are_sent_back_to_the_model() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = project(&tmp.path().join("p"), None, "");
    let wrong = vec![
        forged("rtl/lfsr.v", "module lfsr; endmodule\n"),
        forged("tb/test.v", "module test_lfsr; endmodule\n"),
    ];
    let right = vec![
        forged("rtl/lfsr.v", "module lfsr; endmodule\n"),
        forged("tb/tb_lfsr.v", "module tb_lfsr; endmodule\n"),
    ];
    let mut author = ScriptAuthor::with(vec![reply(wrong), reply(right)]);
    let mut req = build_req();
    req.approve_all = true;
    let out = go(
        &mut ws,
        &req,
        &Budget::default(),
        Some(&mut author),
        &mut ApproveAll,
        &FakeRunner::all_ok(),
    );

    assert_eq!(out.record.outcome, Outcome::Succeeded);
    assert_eq!(author.tasks.len(), 2);
    assert!(
        author.tasks[1].prompt.contains("tb_<name>"),
        "{}",
        author.tasks[1].prompt
    );
    assert!(
        !ws.project.root().join("tb/test.v").exists(),
        "nothing of the first answer was written"
    );
    assert_eq!(ws.project.manifest.project.top, "lfsr");
    assert_eq!(ws.project.manifest.sim.as_ref().unwrap().top, "tb_lfsr");
}

#[test]
fn set_tops_keeps_comments_turns_on_the_sim_sample_and_fixes_a_testbench_glob() {
    let base = "[project]\nname = \"x\"\ntop = \"top\"\n";
    let with_sample = indie_project::with_reference(base);
    let out = engine::set_tops(&with_sample, "lfsr", "tb_lfsr").unwrap();
    assert_eq!(
        out.lines().filter(|l| l.starts_with("[sim]")).count(),
        1,
        "{out}"
    );
    let m = indie_project::parse_manifest(&out).unwrap();
    assert_eq!(m.project.top, "lfsr");
    let sim = m.sim.unwrap();
    assert_eq!(
        (sim.top.as_str(), sim.testbench.as_slice()),
        ("tb_lfsr", ["tb/**/*.v".to_string()].as_slice())
    );
    // A testbench glob that would miss the new file is replaced; one that matches is kept.
    let narrow = format!("{base}[sim]\ntestbench = [\"tb/tb_top.v\"]\ntop = \"tb_top\"\n");
    assert!(
        engine::set_tops(&narrow, "lfsr", "tb_lfsr")
            .unwrap()
            .contains("testbench = [\"tb/**/*.v\"]")
    );
    let wide = format!("{base}[sim]\ntestbench = [\"tb/*.v\"] # mine\ntop = \"tb_top\"\n");
    assert!(
        engine::set_tops(&wide, "lfsr", "tb_lfsr")
            .unwrap()
            .contains("testbench = [\"tb/*.v\"] # mine")
    );
}

// ---- readiness: which steps a run would do, before it starts ----

#[test]
fn readiness_says_which_steps_run_and_what_the_others_need() {
    let tmp = tempfile::tempdir().unwrap();
    let state = |ws: &Workspace, writes: bool| -> Vec<(Step, &'static str, Option<&'static str>)> {
        readiness(ws, writes)
            .into_iter()
            .map(|r| (r.step, r.state, r.note))
            .collect()
    };

    // No PDK, no [sim]: design and checks only.
    let ws = project(&tmp.path().join("a"), None, "");
    let s = state(&ws, false);
    assert_eq!(s[0], (Step::Lint, "ready", None));
    assert_eq!(s[1].1, "needs", "no testbench yet");
    assert_eq!(
        s[2],
        (Step::Formal, "skipped", Some("no assertions in the RTL"))
    );
    assert_eq!(s[3], (Step::Synth, "ready", None));
    assert_eq!(
        (s[4].0, s[4].1, s[4].2),
        (
            Step::Flow,
            "needs",
            Some("choose a PDK (Implement, top right)")
        )
    );
    assert_eq!(s[5].1, "needs");
    // Describing a design: the run writes the testbench, and formal follows the design.
    let s = state(&ws, true);
    assert_eq!(s[1], (Step::Sim, "ready", None));
    assert_eq!(
        s[2],
        (
            Step::Formal,
            "ready",
            Some("runs if the design has assertions")
        )
    );

    // A PDK without a clock: the flow needs the clock first (it would fail without one).
    let ws = project(&tmp.path().join("b"), None, "[pdk]\nname = \"sky130A\"\n");
    assert_eq!(
        state(&ws, true)[4],
        (
            Step::Flow,
            "needs",
            Some("set the clock (Implement, Tasks)")
        )
    );

    // PDK and clock: everything is ready.
    let ws = project(&tmp.path().join("c"), Some("sky130A"), "");
    let s = state(&ws, true);
    assert!(s.iter().all(|(_, st, _)| *st == "ready"), "{s:?}");
}
