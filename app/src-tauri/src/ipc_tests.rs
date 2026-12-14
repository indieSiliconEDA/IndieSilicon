//! Keeps the TypeScript bridge types (`app/src/ipc/`) honest. The Rust types are
//! serialised here and compared with the JSON files in `app/src/ipc/fixtures/`; the TS
//! tests (`app/src/ipc/ipc.test.ts`) parse the very same files. If a core type changes
//! shape, this test fails until the fixture is regenerated and the TS types are updated.
//!
//! Regenerate with: `UPDATE_FIXTURES=1 cargo test -p indie-app ipc_fixtures`

use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone};
use indie_core::doctor::{BackendStatus, DoctorReport, ToolStatus};
use indie_core::run::CommandRecord;
use indie_core::{Diagnostic, Event, RunRecord, Severity};
use indie_tools::Stage;
use serde::Serialize;
use serde_json::{Value, json};

use crate::commands::{ProjectInfo, RunEventPayload, RunFinishedPayload, TemplateInfo};
use crate::files::{NodeKind, TreeNode};

const FIXED_TIME: &str = "2026-11-26T10:00:00+00:00";

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/ipc/fixtures")
}

/// `started` carries the machine's UTC offset; pin it so fixtures are portable.
fn pin_timestamps(v: &mut Value) {
    match v {
        Value::Object(map) => {
            for (k, child) in map.iter_mut() {
                if k == "started" {
                    let text = child.as_str().expect("started is a string");
                    chrono::DateTime::parse_from_rfc3339(text)
                        .expect("started must be RFC 3339 (the TS parser relies on it)");
                    *child = Value::String(FIXED_TIME.into());
                } else {
                    pin_timestamps(child);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(pin_timestamps),
        _ => {}
    }
}

fn check(name: &str, sample: &impl Serialize) {
    let mut actual = serde_json::to_value(sample).unwrap();
    pin_timestamps(&mut actual);
    let path = fixtures_dir().join(name);
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::create_dir_all(fixtures_dir()).unwrap();
        let mut text = serde_json::to_string_pretty(&actual).unwrap();
        text.push('\n');
        std::fs::write(&path, text).unwrap();
        return;
    }
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "missing fixture {}: {e}. Run with UPDATE_FIXTURES=1 to create it.",
            path.display()
        )
    });
    let expected: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        actual, expected,
        "{name} drifted from the Rust type. Regenerate with UPDATE_FIXTURES=1 and update app/src/ipc/types.ts"
    );
}

fn started() -> chrono::DateTime<Local> {
    Local.with_ymd_and_hms(2026, 11, 26, 10, 0, 0).unwrap()
}

fn sim_record() -> RunRecord {
    RunRecord {
        op: "sim".into(),
        ok: true,
        summary: "PASS (icarus)".into(),
        run_dir: "C:/proj/runs/sim/20261126-100000".into(),
        started: started(),
        duration_ms: 412,
        commands: vec![
            CommandRecord {
                tool: "iverilog".into(),
                backend: "native".into(),
                argv: vec!["iverilog".into(), "-o".into(), "sim.vvp".into()],
                exit_code: Some(0),
                duration_ms: 120,
                timed_out: false,
                cancelled: false,
            },
            CommandRecord {
                tool: "vvp".into(),
                backend: "native".into(),
                argv: vec!["vvp".into(), "sim.vvp".into()],
                exit_code: Some(0),
                duration_ms: 290,
                timed_out: false,
                cancelled: false,
            },
        ],
        diagnostics: vec![],
        metrics: json!({ "verdict": "pass", "sim_time_ns": 1200 }),
        artifacts: vec!["C:/proj/runs/sim/20261126-100000/log.txt".into()],
    }
}

fn lint_record() -> RunRecord {
    RunRecord {
        op: "lint".into(),
        ok: false,
        summary: "1 error, 1 warning".into(),
        run_dir: "C:/proj/runs/lint/20261126-100100".into(),
        started: started(),
        duration_ms: 95,
        commands: vec![CommandRecord {
            tool: "iverilog".into(),
            backend: "native".into(),
            argv: vec!["iverilog".into(), "-t".into(), "null".into()],
            exit_code: None,
            duration_ms: 95,
            timed_out: false,
            cancelled: true,
        }],
        diagnostics: vec![
            Diagnostic::new(Severity::Error, "iverilog", "syntax error").at(
                "C:/proj/rtl/counter.v".into(),
                Some(12),
                Some(5),
            ),
            Diagnostic::new(Severity::Warning, "verilator", "Signal is not used: 'x'")
                .at("C:/proj/rtl/counter.v".into(), Some(3), None)
                .with_code(Some("UNUSED".into())),
            Diagnostic::new(Severity::Note, "iverilog", "no source location"),
        ],
        metrics: json!({}),
        artifacts: vec![],
    }
}

#[test]
fn ipc_fixtures_run_records() {
    check("run_record_sim.json", &sim_record());
    check("run_record_lint.json", &lint_record());
}

#[test]
fn ipc_fixtures_events() {
    let events = vec![
        Event::RunStarted {
            op: "sim".into(),
            run_dir: "C:/proj/runs/sim/20261126-100000".into(),
        },
        Event::Command {
            tool: "vvp".into(),
            backend: "wsl:Ubuntu".into(),
            argv: vec!["vvp".into(), "sim.vvp".into()],
        },
        Event::Line {
            stream: indie_exec::Stream::Stdout,
            text: "count = 5".into(),
        },
        Event::Line {
            stream: indie_exec::Stream::Stderr,
            text: "warning: something".into(),
        },
    ];
    check("events.json", &events);

    let payload = RunEventPayload {
        run_id: "run-1".into(),
        event: events[2].clone(),
    };
    check("run_event_payload.json", &payload);
}

#[test]
fn ipc_fixtures_run_finished() {
    check(
        "run_finished_ok.json",
        &RunFinishedPayload {
            run_id: "run-1".into(),
            record: Some(sim_record()),
            error: None,
        },
    );
    check(
        "run_finished_error.json",
        &RunFinishedPayload {
            run_id: "run-2".into(),
            record: None,
            error: Some("no RTL files match [sources]".into()),
        },
    );
}

#[test]
fn ipc_fixtures_doctor_and_project() {
    let report = DoctorReport {
        backends: vec![
            BackendStatus {
                label: "native".into(),
                available: true,
            },
            BackendStatus {
                label: "wsl:Ubuntu".into(),
                available: false,
            },
        ],
        tools: vec![
            ToolStatus {
                name: "iverilog",
                purpose: "Icarus Verilog compiler",
                stage: Stage::Simulation,
                phase: 0,
                found: true,
                backend: Some("native".into()),
                program: Some("C:/iverilog/bin/iverilog.exe".into()),
                version: Some("Icarus Verilog version 14.0".into()),
            },
            ToolStatus {
                name: "yosys",
                purpose: "Yosys synthesis",
                stage: Stage::Synthesis,
                phase: 0,
                found: false,
                backend: None,
                program: None,
                version: None,
            },
        ],
    };
    check("doctor_report.json", &report);

    check(
        "project_info.json",
        &ProjectInfo {
            name: "counter".into(),
            root: "C:/proj".into(),
            top: "counter".into(),
            backends: report.backends.clone(),
            has_sim: true,
            has_tests: false,
            sim_top: Some("tb_counter".into()),
            engine: Some(crate::commands::EngineLocation {
                distro: "indie-engine-1".into(),
                path: "/home/indie/counter".into(),
            }),
        },
    );
    check(
        "templates.json",
        &vec![TemplateInfo {
            name: "counter".into(),
            description: "8-bit counter".into(),
        }],
    );
    check(
        "tree.json",
        &vec![
            TreeNode {
                name: "rtl".into(),
                path: "C:/proj/rtl".into(),
                kind: NodeKind::Dir,
                children: Some(vec![TreeNode {
                    name: "counter.v".into(),
                    path: "C:/proj/rtl/counter.v".into(),
                    kind: NodeKind::File,
                    children: None,
                }]),
            },
            TreeNode {
                name: "indie.toml".into(),
                path: "C:/proj/indie.toml".into(),
                kind: NodeKind::File,
                children: None,
            },
        ],
    );
}

/// The three cases the stage shell is built against (U1b): an empty project, a mixed one and
/// a Learning-PDK project with everything passing.
#[test]
fn ipc_fixtures_project_status() {
    use indie_core::status::{PdkKind, ProjectStatus, StageId, StageStatus, State, StatusCheck};

    const AT: &str = "2026-11-26T10:00:01+00:00";
    fn chk(id: &str, label: &str, state: State, run: Option<&str>) -> StatusCheck {
        StatusCheck {
            id: id.into(),
            label: label.into(),
            state,
            run: run.map(Into::into),
            finished_at: run.map(|_| AT.into()),
        }
    }
    fn stage(stage: StageId, state: State, summary: &str, checks: Vec<StatusCheck>) -> StageStatus {
        StageStatus {
            stage,
            state,
            summary: summary.into(),
            checks,
        }
    }
    use State::{Fail, NotRun, Ok, Warn};

    let verify_checks = |lint: State, sim: State| {
        let run = |s: State, op: &str| (s != NotRun).then(|| format!("{op}/20261126-100000"));
        let (lr, sr) = (run(lint, "lint"), run(sim, "sim"));
        vec![
            chk("lint", "Lint", lint, lr.as_deref()),
            chk("sim", "Simulation", sim, sr.as_deref()),
            chk("test", "Tests", NotRun, None),
            chk("formal", "Formal", NotRun, None),
            chk("equiv", "Equivalence", NotRun, None),
            chk("gls", "Gate-level sim", NotRun, None),
            chk("coverage", "Coverage", NotRun, None),
        ]
    };
    let not_run = |s: StageId, label: &str, id: &str| {
        stage(s, NotRun, "not run yet", vec![chk(id, label, NotRun, None)])
    };

    let empty = ProjectStatus {
        stages: vec![
            stage(
                StageId::Design,
                NotRun,
                "no source files yet",
                vec![
                    chk("sources", "Source files", NotRun, None),
                    chk("lint", "Lint", NotRun, None),
                ],
            ),
            stage(
                StageId::Verify,
                NotRun,
                "not run yet",
                verify_checks(NotRun, NotRun),
            ),
            stage(
                StageId::Synthesize,
                NotRun,
                "not run yet",
                vec![
                    chk("synth", "Synthesis", NotRun, None),
                    chk("sta", "Timing (pre-layout)", NotRun, None),
                ],
            ),
            not_run(StageId::Implement, "Flow", "flow"),
            not_run(StageId::Analyze, "Signoff", "signoff"),
        ],
        pdk_class: None,
        learning_note: None,
    };
    check("project_status_empty.json", &empty);

    let mixed = ProjectStatus {
        stages: vec![
            stage(
                StageId::Design,
                Warn,
                "3 source files; lint ok, 2 warnings",
                vec![
                    chk("sources", "Source files", Ok, None),
                    chk("lint", "Lint", Warn, Some("lint/20261126-100000")),
                ],
            ),
            stage(
                StageId::Verify,
                Warn,
                "lint ok, 2 warnings; sim passed",
                verify_checks(Warn, Ok),
            ),
            stage(
                StageId::Synthesize,
                Ok,
                "synth passed",
                vec![
                    chk("synth", "Synthesis", Ok, Some("synth/20261126-100000")),
                    chk("sta", "Timing (pre-layout)", NotRun, None),
                ],
            ),
            stage(
                StageId::Implement,
                Fail,
                "flow failed",
                vec![chk("flow", "Flow", Fail, Some("flow/20261126-110000"))],
            ),
            not_run(StageId::Analyze, "Signoff", "signoff"),
        ],
        pdk_class: Some(PdkKind::Fab),
        learning_note: None,
    };
    // The design stage line above says "3 source files"; the check carries no run.
    check("project_status_mixed.json", &mixed);

    let all_ok =
        |s: StageId, summary: &str, checks: Vec<StatusCheck>| stage(s, Ok, summary, checks);
    let flow = "flow/20261126-110000";
    let learning = ProjectStatus {
        stages: vec![
            all_ok(
                StageId::Design,
                "3 source files; lint ok",
                vec![
                    chk("sources", "Source files", Ok, None),
                    chk("lint", "Lint", Ok, Some("lint/20261126-100000")),
                ],
            ),
            all_ok(
                StageId::Verify,
                "lint ok; sim passed",
                verify_checks(Ok, Ok),
            ),
            all_ok(
                StageId::Synthesize,
                "synth passed; sta passed",
                vec![
                    chk("synth", "Synthesis", Ok, Some("synth/20261126-100000")),
                    chk(
                        "sta",
                        "Timing (pre-layout)",
                        Ok,
                        Some("sta/20261126-100000"),
                    ),
                ],
            ),
            all_ok(
                StageId::Implement,
                "flow finished",
                vec![chk("flow", "Flow", Ok, Some(flow))],
            ),
            all_ok(
                StageId::Analyze,
                "all signoff checks pass",
                vec![
                    chk("signoff.sta", "timing (STA)", Ok, Some(flow)),
                    chk("signoff.drc", "DRC", Ok, Some(flow)),
                    chk("signoff.lvs", "LVS", Ok, Some(flow)),
                    chk("signoff.antenna", "antenna", Ok, Some(flow)),
                    chk(
                        "signoff.max_slew_cap_fanout",
                        "max slew/cap/fanout",
                        Ok,
                        Some(flow),
                    ),
                ],
            ),
        ],
        pdk_class: Some(PdkKind::Learning),
        learning_note: Some("Predictive PDK, not manufacturable".into()),
    };
    check("project_status_learning.json", &learning);
}

/// What the Home page is built against (U2): a new project (nothing ran, every number null),
/// a mixed one and a Learning-PDK project with everything passing; plus the recent list.
#[test]
fn ipc_fixtures_project_summary() {
    use indie_core::status::PdkKind;
    use indie_core::summary::{ConstraintsInfo, LastRun, ProjectSummary, StaSummary, SynthSummary};

    const AT: &str = "2026-11-26T10:00:01+00:00";
    let empty = ProjectSummary {
        name: "blink".into(),
        pdk: None,
        pdk_class: None,
        learning_note: None,
        top: "blink".into(),
        modified: Some(AT.into()),
        language: Some("SystemVerilog".into()),
        constraints: None,
        last_run: None,
        synth: None,
        sta: None,
    };
    check("project_summary_empty.json", &empty);

    let mixed = ProjectSummary {
        name: "uart_tx".into(),
        pdk: Some("sky130".into()),
        pdk_class: Some(PdkKind::Fab),
        top: "uart_tx".into(),
        language: Some("Verilog".into()),
        constraints: Some(ConstraintsInfo {
            clock_port: "clk".into(),
            clock_period_ns: 10.0,
        }),
        last_run: Some(LastRun {
            op: "sta".into(),
            ok: false,
            finished_at: Some(AT.into()),
            summary: "setup violated by 0.4 ns".into(),
        }),
        synth: Some(SynthSummary {
            run: "synth/20261126-100000".into(),
            cells: Some(1204),
            area_um2: None,
        }),
        sta: Some(StaSummary {
            run: "sta/20261126-100100".into(),
            wns_ns: Some(-0.4),
            fmax_mhz: Some(96.2),
        }),
        ..empty.clone()
    };
    check("project_summary_mixed.json", &mixed);

    let learning = ProjectSummary {
        name: "counter".into(),
        pdk: Some("asap7".into()),
        pdk_class: Some(PdkKind::Learning),
        learning_note: Some("Predictive PDK, not manufacturable".into()),
        top: "counter".into(),
        language: Some("SystemVerilog".into()),
        constraints: Some(ConstraintsInfo {
            clock_port: "clk".into(),
            clock_period_ns: 5.0,
        }),
        last_run: Some(LastRun {
            op: "flow".into(),
            ok: true,
            finished_at: Some(AT.into()),
            summary: "flow finished".into(),
        }),
        synth: Some(SynthSummary {
            run: "synth/20261126-100000".into(),
            cells: Some(96),
            area_um2: Some(12.4),
        }),
        sta: Some(StaSummary {
            run: "sta/20261126-100100".into(),
            wns_ns: Some(0.8),
            fmax_mhz: Some(238.1),
        }),
        ..empty.clone()
    };
    check("project_summary_learning.json", &learning);

    use crate::home::RecentProject;
    let recent = vec![
        RecentProject {
            path: "C:/work/uart_tx".into(),
            name: "uart_tx".into(),
            opened_at: AT.into(),
            summary: Some(mixed),
            engine: Some(crate::commands::EngineLocation {
                distro: "indie-engine-1".into(),
                path: "/home/indie/uart_tx".into(),
            }),
        },
        RecentProject {
            path: "C:/work/counter".into(),
            name: "counter".into(),
            opened_at: AT.into(),
            summary: Some(learning),
            engine: None,
        },
        RecentProject {
            path: "C:/work/blink".into(),
            name: "blink".into(),
            opened_at: AT.into(),
            summary: Some(empty),
            engine: None,
        },
        RecentProject {
            path: "C:/work/old".into(),
            name: "old".into(),
            opened_at: AT.into(),
            summary: None,
            engine: None,
        },
    ];
    check("recent_projects.json", &recent);
}

#[test]
fn ipc_fixtures_runs_dock() {
    use crate::runs_dock::{DockRun, RunLog};
    use indie_flow::history::RunStatus;

    fn run(
        number: usize,
        op: &str,
        name: &str,
        status: RunStatus,
        ms: Option<u64>,
        summary: &str,
    ) -> DockRun {
        DockRun {
            number,
            id: format!("{op}/{name}"),
            op: op.into(),
            name: name.into(),
            status,
            duration_ms: ms,
            started: Some("2026-11-26T10:00:00+00:00".into()),
            summary: summary.into(),
            design: "uart_tx".into(),
            errors: usize::from(status == RunStatus::Failed),
            warnings: 0,
        }
    }
    let rows = vec![
        run(
            5,
            "synth",
            "20261126-100400",
            RunStatus::Incomplete,
            None,
            "",
        ),
        run(
            4,
            "flow",
            "20261126-100300",
            RunStatus::Cancelled,
            Some(61_500),
            "cancelled in cts",
        ),
        run(
            3,
            "lint",
            "20261126-100200",
            RunStatus::Failed,
            Some(420),
            "1 error",
        ),
        run(
            2,
            "sim",
            "20261126-100100",
            RunStatus::Ok,
            Some(1_800),
            "PASS (icarus)",
        ),
        run(1, "sim", "20261126-100000", RunStatus::Corrupt, None, ""),
    ];
    check("runs_list.json", &rows);
    check(
        "run_log.json",
        &RunLog {
            text: "$ [native] iverilog -o sim.vvp rtl/counter.v\nPASS\n".into(),
            truncated: true,
            total_bytes: 9_000_000,
        },
    );
}
