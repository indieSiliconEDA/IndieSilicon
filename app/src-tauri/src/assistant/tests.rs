//! Tests of the assistant commands: the pieces that are not a plain call into core (the approval
//! gate, the link allow-list, request checks) and the Rust-written fixtures the webview parses.
//! Regenerate fixtures with `UPDATE_FIXTURES=1 cargo test -p indie-app assistant_fixtures`.

use super::*;
use indie_core::autopilot::{NextStep as RunNextStep, Outcome, ProposalFile, Purpose, StopReason};
use indie_core::status::PdkKind;
use indie_model::pull::{PullEvent, PullResult};
use indie_model::status::{ContextInfo, ContextSource, NextStep, State, StoreInfo};

fn gate_run() -> (Arc<Core>, Arc<Gate>, CancelToken) {
    let core = Arc::new(Core::default());
    let (cancel, gate) = (CancelToken::new(), Arc::new(Gate::default()));
    *lock(&core.run) = Some(RunHandle {
        id: 1,
        cancel: cancel.clone(),
        gate: gate.clone(),
    });
    (core, gate, cancel)
}

fn batch(n: u32) -> ProposalBatch {
    ProposalBatch {
        batch: n,
        purpose: Purpose::Write,
        step: None,
        files: vec![ProposalFile {
            path: "rtl/uart_tx.v".into(),
            new_file: true,
            rationale: "the design".into(),
            diff: "--- /dev/null\n+++ b/rtl/uart_tx.v\n+module uart_tx;\n".into(),
        }],
    }
}

#[test]
fn the_gate_waits_for_the_click_and_an_early_click_is_kept() {
    let (core, gate, cancel) = gate_run();
    // The click for batch 2 lands before the engine asks (the event was already out).
    assert!(decide(&core, 2, "approve").unwrap());
    let mut a = GateApprover { gate: gate.clone() };
    assert_eq!(a.decide(&batch(2), &cancel), Decision::Approve);

    // A click that arrives while the approver waits.
    let c2 = core.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        decide(&c2, 3, "reject").unwrap()
    });
    assert_eq!(a.decide(&batch(3), &cancel), Decision::Reject);
    assert!(t.join().unwrap());

    // An answer for another batch is not used.
    assert!(decide(&core, 9, "approve").unwrap());
    let c3 = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        c3.cancel();
    });
    assert_eq!(a.decide(&batch(4), &cancel), Decision::Pending);
}

#[test]
fn nothing_is_decided_without_a_run_and_a_typo_is_an_error() {
    let core = Core::default();
    assert!(!decide(&core, 1, "approve").unwrap());
    let (core, _, _) = gate_run();
    assert!(decide(&core, 1, "yes").is_err());
}

#[test]
fn a_chat_on_this_computer_does_not_inherit_a_remote_default() {
    let default = indie_project::AgentSection {
        local_base_url: Some("https://integrate.api.nvidia.com/v1".into()),
        allow_remote: Some(true),
        ..Default::default()
    };
    let chat = ModelChoice {
        provider: "local".into(),
        model: Some("qwen2.5-coder:7b".into()),
        endpoint: None,
        allow_remote: false,
    };
    let merged = overlay(Some(&default), section_for(chat).unwrap());
    assert_eq!(merged.local_base_url, None);
    let cfg = indie_agent::LocalConfig::resolve(Some(&merged), None, None);
    assert!(cfg.checked_base().is_ok(), "{cfg:?}");
}

#[test]
fn this_computers_model_is_one_that_is_downloaded() {
    let store = tempfile::tempdir().unwrap();
    let catalog = Catalog::builtin();
    let rec = catalog.models[0].tag.clone();
    let other = catalog.models[1].tag.clone();
    assert_eq!(
        pick_downloaded(store.path(), &rec, catalog),
        rec,
        "nothing downloaded"
    );
    let put = |tag: &str| {
        let p = indie_model::manifest_path(store.path(), tag).unwrap();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "{}").unwrap();
    };
    put(&other);
    assert_eq!(pick_downloaded(store.path(), &rec, catalog), other);
    put(&format!("{other}-indie"));
    assert_eq!(
        pick_downloaded(store.path(), &rec, catalog),
        format!("{other}-indie")
    );
    put(&rec);
    assert_eq!(pick_downloaded(store.path(), &rec, catalog), rec);
}

#[test]
fn only_known_pages_are_opened() {
    assert!(allowed_link("https://ollama.com/download"));
    for m in &Catalog::builtin().models {
        assert!(allowed_link(&m.licence_url), "{}", m.tag);
    }
    for bad in [
        "https://example.com/",
        "http://ollama.com/download",
        "https://ollama.com/download/../x",
        "file:///c:/windows/system32/calc.exe",
        "calc.exe",
        "",
    ] {
        assert!(!allowed_link(bad), "{bad}");
        assert!(assistant_open_link(bad.into()).is_err());
    }
}

fn project(dir: &Path) {
    std::fs::create_dir_all(dir.join("rtl")).unwrap();
    std::fs::write(dir.join("rtl/a.v"), "module a; endmodule\n").unwrap();
    std::fs::write(
        dir.join("indie.toml"),
        "[project]\nname = \"p\"\ntop = \"a\"\n[sources]\nrtl = [\"rtl/*.v\"]\n",
    )
    .unwrap();
}

fn args(prompt: Option<&str>, rtl: &[&str]) -> AutopilotArgs {
    AutopilotArgs {
        prompt: prompt.map(str::to_string),
        rtl: rtl.iter().map(|s| s.to_string()).collect(),
        tb: vec![],
        repair: false,
        until: None,
        formal: None,
        approve_all: false,
        choice: None,
    }
}

#[test]
fn a_run_request_is_checked_before_anything_starts() {
    let d = tempfile::tempdir().unwrap();
    project(d.path());
    let root = d.path().to_str().unwrap();
    let err = |a: &AutopilotArgs| prepare_run(root, a).err().unwrap();
    assert!(err(&args(None, &[])).contains("describe the block"));
    assert!(err(&args(Some("a fifo"), &["rtl/a.v"])).contains("not both"));
    // Containment is the core's: no `..`, no absolute path.
    assert!(err(&args(None, &["../x.v"])).contains("inside the project"));
    #[cfg(windows)]
    for p in ["C:/Windows/x.v", "C:x.v"] {
        assert!(err(&args(None, &[p])).contains("inside the project"), "{p}");
    }
    assert!(err(&args(None, &["rtl/none.v"])).contains("matches no file"));
    let mut bad_step = args(None, &["rtl/a.v"]);
    bad_step.until = Some("tapeout".into());
    assert!(err(&bad_step).contains("unknown step"));
    // Own RTL: no model is built, so no key or server is needed.
    let (_, req, _, author) = prepare_run(root, &args(None, &["rtl/a.v"])).unwrap();
    assert!(author.is_none() && req.prompt.is_none());
}

#[test]
fn a_run_uses_the_chat_tabs_model_over_the_default() {
    let d = tempfile::tempdir().unwrap();
    project(d.path());
    let root = d.path().to_str().unwrap();
    let mut a = args(Some("a fifo"), &[]);
    a.choice = Some(ModelChoice {
        provider: "local".into(),
        model: Some("the-chat-model".into()),
        endpoint: None,
        allow_remote: false,
    });
    let (_, req, _, author) = prepare_run(root, &a).unwrap();
    assert!(author.is_some());
    assert_eq!(
        (req.provider.as_str(), req.model.as_str()),
        ("local", "the-chat-model")
    );
    // A remote address still needs the user's permission.
    a.choice = Some(ModelChoice {
        provider: "local".into(),
        model: Some("m".into()),
        endpoint: Some("https://example.com/v1".into()),
        allow_remote: false,
    });
    assert!(prepare_run(root, &a).is_err());
}

#[test]
fn a_project_that_picks_a_provider_keeps_the_choice_in_indie_toml() {
    let d = tempfile::tempdir().unwrap();
    project(d.path());
    // A project with its own provider keeps later choices in its indie.toml (projects without one
    // follow the app-wide choice, which this test process has no file for).
    let toml = d.path().join("indie.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(
        &toml,
        format!(
            "{text}
[agent]
provider = \"claude\"
"
        ),
    )
    .unwrap();
    let root = Some(d.path().to_str().unwrap().to_string());
    let choice = |p: &str, m: Option<&str>, e: Option<&str>, r: bool| ModelChoice {
        provider: p.into(),
        model: m.map(str::to_string),
        endpoint: e.map(str::to_string),
        allow_remote: r,
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let run = |c: ModelChoice| rt.block_on(model_use(root.clone(), c));
    run(choice("local", Some("qwen2.5-coder:7b"), None, false)).unwrap();
    let t = std::fs::read_to_string(d.path().join("indie.toml")).unwrap();
    assert!(t.contains("provider = \"local\"") && t.contains("qwen2.5-coder:7b"));
    assert!(
        run(choice(
            "local",
            Some("m"),
            Some("http://example.com:1"),
            false
        ))
        .is_err()
    );
    assert!(run(choice("gemini", None, None, false)).is_err());
    run(choice("claude", None, None, false)).unwrap();
    assert!(
        std::fs::read_to_string(d.path().join("indie.toml"))
            .unwrap()
            .contains("provider = \"claude\"")
    );
    let e = rt
        .block_on(model_use(
            Some(d.path().join("none").to_str().unwrap().into()),
            choice("claude", None, None, false),
        ))
        .unwrap_err();
    assert!(e.contains("no place to save"), "{e}");
}

// ---- fixtures ----

fn payload(run: u64, ts_ms: u64, e: &AutopilotEvent) -> Value {
    json!({"run": run, "ts_ms": ts_ms, "event": serde_json::to_value(e).unwrap()})
}

fn status_view(provider: &'static str, state: State, step: NextStep, models: &[&str]) -> Value {
    let local = local_status(provider, state, step, models);
    let view = ModelStatusView {
        provider,
        model: if provider == "local" {
            "qwen2.5-coder:7b".into()
        } else {
            "claude-sonnet-5-5".into()
        },
        claude_model: "claude-sonnet-5-5".into(),
        claude_configured: true,
        allow_remote: state == State::EndpointNotAllowed,
        local,
        ollama: None,
    };
    serde_json::to_value(view).unwrap()
}

fn local_status(
    provider: &str,
    state: State,
    step: NextStep,
    models: &[&str],
) -> indie_model::Status {
    indie_model::Status {
        state,
        ollama_installed: state != State::OllamaMissing,
        ollama_path: (state != State::OllamaMissing)
            .then(|| r"C:\Users\me\AppData\Local\Programs\Ollama\ollama.exe".to_string()),
        running: !matches!(
            state,
            State::OllamaMissing | State::OllamaNotRunning | State::EndpointNotAllowed
        ),
        base_url: if state == State::EndpointNotAllowed {
            "http://192.168.1.20:11434".into()
        } else {
            "http://127.0.0.1:11434".into()
        },
        configured_model: "qwen2.5-coder:7b".into(),
        models: models.iter().map(|m| m.to_string()).collect(),
        store: StoreInfo {
            path: r"F:\Qwen2.5\Models".into(),
            source: "OLLAMA_MODELS",
            free_bytes: Some(54_100_000_000),
            total_bytes: Some(785_000_000_000),
        },
        context: match state {
            State::ModelNeedsContext => Some(ContextInfo {
                tokens: 4096,
                source: ContextSource::AssumedDefault,
                sufficient: false,
                model_max: Some(32768),
            }),
            State::Ready if provider == "local" => Some(ContextInfo {
                tokens: 16384,
                source: ContextSource::Requested,
                sufficient: true,
                model_max: Some(32768),
            }),
            _ => None,
        },
        next_step: step,
    }
}

fn step(message: &str, url: Option<&str>, action: Option<&str>, tag: Option<&str>) -> NextStep {
    NextStep {
        message: message.into(),
        url: url.map(str::to_string),
        action: action.map(str::to_string),
        tag: tag.map(str::to_string),
    }
}

fn started(learning: bool, approve_all: bool) -> AutopilotEvent {
    AutopilotEvent::Started {
        run_id: "20261202-100000".into(),
        prompt: Some("a UART transmitter, 8N1".into()),
        provider: "local".into(),
        model: "qwen2.5-coder:7b".into(),
        approve_all,
        pdk: Some(if learning { "nangate45" } else { "sky130A" }.into()),
        pdk_kind: Some(if learning {
            PdkKind::Learning
        } else {
            PdkKind::Fab
        }),
        steps: Step::ALL.to_vec(),
        budget: Budget::default(),
    }
}

fn run_events(learning: bool) -> Vec<AutopilotEvent> {
    let finished = |step: Step, ok: bool, summary: &str| AutopilotEvent::StepFinished {
        step,
        ok,
        skipped: false,
        summary: summary.into(),
        run_dir: Some(format!("runs/{}/20261202-100100", step.name())),
        duration_ms: 1200,
    };
    let mut ev = vec![
        started(learning, false),
        AutopilotEvent::ModelRequest {
            purpose: Purpose::Write,
            step: None,
            attempt: 1,
        },
        AutopilotEvent::ModelResponse {
            input_tokens: 1500,
            output_tokens: 900,
            files: 2,
            rejected: vec![],
            note: "called propose_edit x2".into(),
            duration_ms: 41_000,
        },
        AutopilotEvent::ProposalBatch(ProposalBatch {
            batch: 1,
            purpose: Purpose::Write,
            step: None,
            files: vec![
                ProposalFile {
                    path: "rtl/uart_tx.v".into(),
                    new_file: true,
                    rationale: "the transmitter".into(),
                    diff: "--- /dev/null\n+++ b/rtl/uart_tx.v\n@@ -0,0 +1,3 @@\n+module uart_tx(input clk);\n+  // 8N1\n+endmodule\n".into(),
                },
                ProposalFile {
                    path: "tb/tb_uart_tx.v".into(),
                    new_file: true,
                    rationale: "the testbench".into(),
                    diff: "--- /dev/null\n+++ b/tb/tb_uart_tx.v\n@@ -0,0 +1,2 @@\n+module tb_uart_tx;\n+endmodule\n".into(),
                },
            ],
        }),
        AutopilotEvent::Approval {
            batch: 1,
            decision: Decision::Approve,
            automatic: false,
        },
        AutopilotEvent::StepStarted {
            step: Step::Lint,
            attempt: 1,
        },
        finished(Step::Lint, true, "0 errors"),
        AutopilotEvent::StepStarted {
            step: Step::Sim,
            attempt: 1,
        },
        finished(Step::Sim, false, "1 test failed"),
        AutopilotEvent::RepairAttempt {
            step: Step::Sim,
            n: 1,
            of: 3,
        },
        AutopilotEvent::StepStarted {
            step: Step::Sim,
            attempt: 2,
        },
        finished(Step::Sim, true, "all tests passed"),
    ];
    for s in [Step::Formal, Step::Synth, Step::Flow, Step::Signoff] {
        ev.push(AutopilotEvent::StepStarted {
            step: s,
            attempt: 1,
        });
        ev.push(finished(s, true, "ok"));
    }
    ev.push(AutopilotEvent::Finished {
        outcome: Outcome::Succeeded,
        report: if learning {
            "Autopilot finished: all signoff checks pass. Predictive PDK, not manufacturable."
        } else {
            "Autopilot finished: signoff is ready."
        }
        .into(),
        report_paths: vec![
            "runs/autopilot/20261202-100000/autopilot.json".into(),
            "runs/signoff/20261202-100900".into(),
        ],
        next_step: (!learning).then(|| RunNextStep {
            command: "indie tapeout <shuttle> --package-only".into(),
            note: "prepares a local package only and submits nothing".into(),
        }),
    });
    ev
}

fn stopped_events() -> Vec<AutopilotEvent> {
    vec![
        started(true, true),
        AutopilotEvent::Approval {
            batch: 1,
            decision: Decision::Approve,
            automatic: true,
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
            run_dir: Some("runs/lint/20261202-100100".into()),
            duration_ms: 900,
        },
        AutopilotEvent::StepStarted {
            step: Step::Sim,
            attempt: 1,
        },
        AutopilotEvent::StepFinished {
            step: Step::Sim,
            ok: false,
            skipped: false,
            summary: "compile error".into(),
            run_dir: Some("runs/sim/20261202-100200".into()),
            duration_ms: 800,
        },
        AutopilotEvent::RepairAttempt {
            step: Step::Sim,
            n: 3,
            of: 3,
        },
        AutopilotEvent::Stopped {
            reason: StopReason::RepairLimit,
            step: Some(Step::Sim),
            message: "sim still fails after 3 repairs".into(),
        },
        AutopilotEvent::Finished {
            outcome: Outcome::Failed,
            report: "Autopilot stopped at sim after 3 repairs.".into(),
            report_paths: vec!["runs/autopilot/20261202-100000/autopilot.json".into()],
            next_step: None,
        },
    ]
}

fn waiting_events() -> Vec<AutopilotEvent> {
    let mut ev = run_events(true);
    ev.truncate(4);
    ev.push(AutopilotEvent::Stopped {
        reason: StopReason::WaitingForApproval,
        step: None,
        message: "waiting for approval of the proposed files".into(),
    });
    ev.push(AutopilotEvent::Finished {
        outcome: Outcome::WaitingForApproval,
        report: "Nothing was written: the proposal was not approved.".into(),
        report_paths: vec![],
        next_step: None,
    });
    ev
}

/// The Monitor's stream: one write round with streamed text and two tool calls.
fn live_events() -> Vec<AutopilotEvent> {
    use indie_core::autopilot::ModelActivity as A;
    let live = |activity| AutopilotEvent::ModelActivity { activity };
    vec![
        started(false, false),
        AutopilotEvent::ModelRequest {
            purpose: Purpose::Write,
            step: None,
            attempt: 1,
        },
        live(A::Text {
            text: "I will write ".into(),
        }),
        live(A::Text {
            text: "the transmitter.".into(),
        }),
        live(A::ToolCall {
            id: "t1".into(),
            name: "read_file".into(),
            input: json!({"path": "indie.toml"}),
        }),
        live(A::ToolResult {
            id: "t1".into(),
            name: "read_file".into(),
            output: "[project]".into(),
            is_error: false,
        }),
        live(A::ToolCall {
            id: "t2".into(),
            name: "propose_edit".into(),
            input: json!({"path": "rtl/uart_tx.v", "new_content": "module uart_tx(input clk);\nendmodule\n", "rationale": "the transmitter"}),
        }),
        live(A::ToolResult {
            id: "t2".into(),
            name: "propose_edit".into(),
            output: "proposed".into(),
            is_error: false,
        }),
        AutopilotEvent::ModelResponse {
            input_tokens: 1500,
            output_tokens: 900,
            files: 1,
            rejected: vec![],
            note: "tool calls: read_file, propose_edit".into(),
            duration_ms: 12_000,
        },
    ]
}

/// The webview parses exactly these files (the same drift guard as `agent_fixtures`).
#[test]
fn assistant_fixtures_match_what_the_webview_parses() {
    let mut samples: Vec<(&str, Value)> = vec![
        (
            "status_ready",
            status_view(
                "local",
                State::Ready,
                step("Ready: qwen2.5-coder:7b answers on this machine.", None, None, None),
                &["qwen2.5-coder:7b"],
            ),
        ),
        (
            "status_ollama_missing",
            status_view(
                "local",
                State::OllamaMissing,
                step(
                    "Ollama is the free program that runs the model on your computer. Install it from https://ollama.com/download, then check again. IndieSilicon never installs it for you.",
                    Some("https://ollama.com/download"),
                    Some("open_url"),
                    None,
                ),
                &[],
            ),
        ),
        (
            "status_ollama_not_running",
            status_view(
                "local",
                State::OllamaNotRunning,
                step(
                    "Ollama is installed but not running. Open Ollama from the Start menu (it runs in the tray), or run `ollama serve` in a terminal.",
                    None,
                    Some("start_ollama"),
                    None,
                ),
                &[],
            ),
        ),
        (
            "status_model_missing",
            status_view(
                "local",
                State::ModelMissing,
                step(
                    "Ollama has no model 'qwen2.5-coder:7b'. Suggested download: qwen2.5-coder:7b. Nothing is downloaded until you start it.",
                    None,
                    Some("pull"),
                    Some("qwen2.5-coder:7b"),
                ),
                &["llama3.2:1b"],
            ),
        ),
        (
            "status_model_needs_context",
            status_view(
                "local",
                State::ModelNeedsContext,
                step(
                    "'qwen2.5-coder:7b' works with a 4096-token context window, but the assistant needs at least 16384.",
                    None,
                    Some("prepare"),
                    Some("qwen2.5-coder:7b"),
                ),
                &["qwen2.5-coder:7b"],
            ),
        ),
        (
            "status_endpoint_not_allowed",
            status_view(
                "local",
                State::EndpointNotAllowed,
                step(
                    "http://192.168.1.20:11434 is not on this machine. Set allow_remote = true under [agent] to use it.",
                    None,
                    None,
                    None,
                ),
                &[],
            ),
        ),
        (
            "status_claude",
            status_view(
                "claude",
                State::Ready,
                step("Ready.", None, None, None),
                &["qwen2.5-coder:7b"],
            ),
        ),
        (
            // A cloud model answers; the Ollama on this computer is reported beside it.
            "status_remote_default",
            serde_json::to_value(ModelStatusView {
                provider: "local",
                model: "vendor/coder".into(),
                claude_model: "claude-sonnet-5-5".into(),
                claude_configured: false,
                allow_remote: true,
                local: indie_model::Status {
                    base_url: "https://integrate.api.nvidia.com/v1".into(),
                    configured_model: "vendor/coder".into(),
                    ..local_status(
                        "local",
                        State::EndpointNotAllowed,
                        step("Remote endpoint.", None, None, None),
                        &[],
                    )
                },
                ollama: Some(local_status(
                    "local",
                    State::Ready,
                    step(
                        "Ready: qwen2.5-coder:7b answers on this machine.",
                        None,
                        None,
                        None,
                    ),
                    &["qwen2.5-coder:7b"],
                )),
            })
            .unwrap(),
        ),
        ("catalog", serde_json::to_value(catalog_view()).unwrap()),
        (
            "recommend",
            {
                let hardware = indie_model::Hardware {
                    total_ram_bytes: 16_500_000_000,
                    free_ram_bytes: 8_000_000_000,
                    gpu_name: Some("NVIDIA GeForce RTX 3050 Ti Laptop GPU".into()),
                    gpu_vram_mib: Some(4096),
                };
                let recommendation = indie_model::recommend(&hardware, Catalog::builtin());
                serde_json::to_value(RecommendView {
                    hardware,
                    recommendation,
                })
                .unwrap()
            },
        ),
        (
            "pull_progress",
            json!({"type": "progress", "tag": "qwen2.5-coder:7b", "event": serde_json::to_value(PullEvent {
                status: "pulling 60e05f210007".into(),
                digest: Some("sha256:60e05f210007".into()),
                bytes_done: 1_900_000_000,
                bytes_total: 4_700_000_000,
                percent: Some(40.4),
                bytes_per_sec: Some(25_000_000.0),
                finished: false,
            }).unwrap()}),
        ),
        (
            "pull_done",
            json!({"type": "result", "tag": "qwen2.5-coder:7b", "result": serde_json::to_value(PullResult::Done {
                tag: "qwen2.5-coder:7b".into(), bytes: 4_700_000_000 }).unwrap()}),
        ),
        (
            "pull_cancelled",
            json!({"type": "result", "tag": "qwen2.5-coder:7b", "result": serde_json::to_value(PullResult::Cancelled {
                tag: "qwen2.5-coder:7b".into(),
                message: "Stopped. Ollama keeps what it already has, so pulling again resumes.".into() }).unwrap()}),
        ),
        (
            "pull_disk",
            json!({"type": "result", "tag": "qwen2.5-coder:14b", "result": serde_json::to_value(PullResult::NotEnoughDisk {
                tag: "qwen2.5-coder:14b".into(), need_bytes: 9_900_000_000, free_bytes: 2_000_000_000,
                store: r"C:\Users\me\.ollama\models".into(),
                message: "Not enough free space at C:\\Users\\me\\.ollama\\models: 9.9 GB needed, 2.0 GB free.".into() }).unwrap()}),
        ),
        (
            "pull_licence",
            json!({"type": "result", "tag": "qwen2.5-coder:3b", "result": serde_json::to_value(PullResult::LicenceNotAccepted {
                tag: "qwen2.5-coder:3b".into(), licence_id: "Qwen-Research".into(),
                licence_label: "Qwen-Research licence: non-commercial".into(),
                licence_url: "https://huggingface.co/Qwen/Qwen2.5-Coder-3B/blob/main/LICENSE".into(),
                message: "Name the licence to accept it.".into() }).unwrap()}),
        ),
        (
            "prepare_result",
            serde_json::to_value(indie_model::PrepareResult {
                base_model: "qwen2.5-coder:7b".into(),
                derived_model: "qwen2.5-coder:7b-indie".into(),
                num_ctx: 16384,
                recorded_in: Some("C:/work/counter/indie.toml".into()),
                message: "Created qwen2.5-coder:7b-indie with a 16384-token context window and recorded it in indie.toml.".into(),
            })
            .unwrap(),
        ),
        (
            "guide_sources",
            serde_json::to_value(vec![
                Chunk {
                    text: "`indie sim` runs the testbench with Icarus and writes a waveform.".into(),
                    source: "reference/cli.md".into(),
                    heading: "indie sim".into(),
                    url_or_path: "reference/cli.md#indie-sim".into(),
                    score: 7.5,
                },
                Chunk {
                    text: "Lint: 1 error in rtl/counter.v".into(),
                    source: "project".into(),
                    heading: "Latest runs".into(),
                    url_or_path: "project#latest-runs".into(),
                    score: 3.25,
                },
            ])
            .unwrap(),
        ),
    ];
    let seq = |events: Vec<AutopilotEvent>| -> Value {
        Value::Array(
            events
                .iter()
                .enumerate()
                .map(|(i, e)| payload(1, 1000 + 1000 * i as u64, e))
                .collect(),
        )
    };
    samples.extend([
        ("autopilot_fab", seq(run_events(false))),
        ("autopilot_learning", seq(run_events(true))),
        ("autopilot_stopped", seq(stopped_events())),
        ("autopilot_waiting", seq(waiting_events())),
        ("autopilot_live", seq(live_events())),
        (
            "autopilot_error",
            json!({"run": 1, "ts_ms": 5, "event": {"type": "error", "message": "could not create the run folder"}}),
        ),
    ]);
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/features/assistant/fixtures");
    for (name, value) in samples {
        let path = dir.join(format!("{name}.json"));
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::create_dir_all(&dir).unwrap();
            let mut text = serde_json::to_string_pretty(&value).unwrap();
            text.push('\n');
            std::fs::write(&path, text).unwrap();
            continue;
        }
        let expected: Value = serde_json::from_str(
            &std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("missing fixture {}: {e}", path.display())),
        )
        .unwrap();
        assert_eq!(expected, value, "fixture {name} drifted; UPDATE_FIXTURES=1");
    }
}

#[test]
fn the_guide_search_cites_docs_pages_without_a_project() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let hits = rt
        .block_on(guide_search(None, "how do I run a simulation".into()))
        .unwrap();
    assert!(!hits.is_empty());
    assert!(
        hits.iter()
            .all(|c| c.url_or_path.contains('#') && !c.text.is_empty())
    );
    assert!(
        hits.iter().all(|c| c.source != "project"),
        "no project open"
    );
}

#[test]
fn closing_the_window_cancels_the_run_and_the_download() {
    let (core, _, cancel) = gate_run();
    let state = AssistantState(core);
    let pull = Arc::new(Notify::new());
    *lock(&state.0.pull) = Some(pull.clone());
    state.close();
    assert!(cancel.is_cancelled());
    // notify_one keeps a permit, so the download's waiter wakes up even if it started waiting later.
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    rt.block_on(async { pull.notified().await });
}

#[test]
fn a_chat_with_its_own_model_still_sees_the_default_local_model() {
    use indie_project::{AgentProvider, AgentSection};
    // The app-wide choice names the local model; this chat picked Claude for itself.
    let app = AgentSection {
        provider: Some(AgentProvider::Local),
        local_model: Some("qwen2.5-coder:3b".into()),
        ..Default::default()
    };
    let claude = AgentSection {
        provider: Some(AgentProvider::Claude),
        ..Default::default()
    };
    let s = resolve_with(None, Some(app.clone()), Some(claude), || unreachable!());
    assert_eq!(s.provider, AgentProvider::Claude);
    assert_eq!(
        s.local.model, "qwen2.5-coder:3b",
        "the panel's local section keeps the default"
    );
    // No tab model: the app-wide choice answers.
    let s = resolve_with(None, Some(app), None, || unreachable!());
    assert_eq!(s.provider, AgentProvider::Local);
    assert_eq!(s.active_model(), "qwen2.5-coder:3b");
}

#[test]
fn no_local_model_named_takes_a_downloaded_one() {
    use indie_project::{AgentProvider, AgentSection};
    let local = AgentSection {
        provider: Some(AgentProvider::Local),
        ..Default::default()
    };
    let s = resolve_with(None, Some(local), None, || "qwen2.5-coder:7b".into());
    assert_eq!(s.active_model(), "qwen2.5-coder:7b");
    let s = resolve_with(None, None, None, || "qwen2.5-coder:7b".into());
    assert_eq!(
        s.local.model, "qwen2.5-coder:7b",
        "nothing configured at all"
    );
    // A remote endpoint never gets a local model name made up for it.
    let remote = AgentSection {
        provider: Some(AgentProvider::Local),
        local_base_url: Some("https://integrate.api.nvidia.com/v1".into()),
        allow_remote: Some(true),
        ..Default::default()
    };
    let s = resolve_with(None, Some(remote), None, || unreachable!());
    assert_eq!(s.local.model, "");
}

#[test]
fn a_finished_autopilot_step_is_announced_as_a_finished_run() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("runs/synth/20261208-194513");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("run.json"), r#"{"op":"synth","ok":true}"#).unwrap();
    let step = |run_dir: Value| json!({"run": 1, "ts_ms": 1, "event": {"type": "step_finished", "step": "synth", "ok": true, "skipped": false, "summary": "", "run_dir": run_dir, "duration_ms": 1}});
    let got = step_run(tmp.path(), &step(json!("runs/synth/20261208-194513"))).unwrap();
    assert_eq!(got["run_id"], "autopilot");
    assert_eq!(got["record"]["op"], "synth");
    // an absolute run folder works too; a skipped step (no folder) and other events are not runs
    assert!(step_run(tmp.path(), &step(json!(dir.to_string_lossy()))).is_some());
    assert!(step_run(tmp.path(), &step(Value::Null)).is_none());
    assert!(step_run(tmp.path(), &json!({"event": {"type": "model_request"}})).is_none());
}
