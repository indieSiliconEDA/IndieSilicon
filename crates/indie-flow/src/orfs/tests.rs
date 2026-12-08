use std::path::{Path, PathBuf};
use std::sync::Mutex;

use indie_exec::Output;
use indie_pdk::PdkClass;
use serde_json::json;

use super::*;
use crate::fake::sample_request_for;
use crate::workdir::PassThrough;

/// Stage files of the real `aes` run on ASAP7 (engine image, ORFS 6922ff9).
const LOGS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/orfs/asap7_aes_logs"
);
const MAKE_OUTPUT: &str = include_str!("../../tests/fixtures/orfs/make_asap7_aes_raw.txt");

fn logs() -> &'static Path {
    Path::new(LOGS)
}

// ------------------------------------------------------------------------------ the config

fn cfg_in(root: &Path) -> FlowConfig {
    let mut c = sample_request_for(root.join("runs/flow/r1"), "asap7", PdkClass::Learning).config;
    c.design.top = "aes_cipher_top".into();
    c.design.sources = vec![root.join("rtl/a.v"), root.join("rtl/b.v")];
    c.design.clock_period_ns = 0.38;
    c
}

fn handle(root: &Path) -> WorkdirHandle {
    WorkdirHandle {
        kind: "pass-through".into(),
        host_root: root.to_path_buf(),
        linux_root: "/work".into(),
    }
}

#[test]
fn config_mk_has_the_derived_variables_and_the_passthrough_wins() {
    let root = std::env::temp_dir().join("orfs-cfg");
    let mut cfg = cfg_in(&root);
    cfg.engine_config
        .insert("CORE_UTILIZATION".into(), json!(25));
    cfg.engine_config.insert("PLACE_DENSITY".into(), json!(0.5));
    cfg.engine_config
        .insert("SYNTH_HIERARCHICAL".into(), json!(true));
    cfg.engine_config
        .insert("ABC_AREA".into(), json!(["a", "b"]));
    cfg.engine_config
        .insert(ORFS_DIR_KEY.into(), json!("/orfs"));
    let mk = orfs_config_mk(&cfg, &handle(&root), "/work/runs/flow/r1/constraint.sdc").unwrap();
    assert!(mk.contains("export PLATFORM = asap7\n"), "{mk}");
    assert!(mk.contains("export DESIGN_NAME = aes_cipher_top\n"));
    assert!(mk.contains("export VERILOG_FILES = /work/rtl/a.v /work/rtl/b.v\n"));
    assert!(mk.contains("export SDC_FILE = /work/runs/flow/r1/constraint.sdc\n"));
    assert!(mk.contains("export CORE_UTILIZATION = 25\n"));
    assert_eq!(mk.matches("CORE_UTILIZATION").count(), 1, "{mk}");
    assert!(mk.contains("export PLACE_DENSITY = 0.5\n"));
    assert!(mk.contains("export SYNTH_HIERARCHICAL = 1\n"));
    assert!(mk.contains("export ABC_AREA = a b\n"));
    assert!(
        !mk.contains(ORFS_DIR_KEY),
        "ORFS_DIR is for indie, not for make"
    );
}

#[test]
fn a_project_relative_sdc_file_becomes_its_linux_path() {
    let root = std::env::temp_dir().join("orfs-cfg");
    let mut cfg = cfg_in(&root);
    cfg.engine_config
        .insert("SDC_FILE".into(), json!("constraints/fifo.sdc"));
    let mk = orfs_config_mk(&cfg, &handle(&root), "/s.sdc").unwrap();
    assert!(
        mk.contains("export SDC_FILE = /work/constraints/fifo.sdc\n"),
        "{mk}"
    );
    assert_eq!(mk.matches("SDC_FILE").count(), 1, "{mk}");
    // A Linux path is kept; a file outside the project is refused.
    cfg.engine_config
        .insert("SDC_FILE".into(), json!("/opt/x.sdc"));
    let mk = orfs_config_mk(&cfg, &handle(&root), "/s.sdc").unwrap();
    assert!(mk.contains("export SDC_FILE = /opt/x.sdc\n"), "{mk}");
    cfg.engine_config
        .insert("SDC_FILE".into(), json!("../elsewhere.sdc"));
    assert!(orfs_config_mk(&cfg, &handle(&root), "/s.sdc").is_err());
}

#[test]
fn config_mk_defaults_the_utilisation_unless_a_die_area_is_given() {
    let root = std::env::temp_dir().join("orfs-cfg");
    let mut cfg = cfg_in(&root);
    let mk = orfs_config_mk(&cfg, &handle(&root), "/s.sdc").unwrap();
    assert!(mk.contains("export CORE_UTILIZATION = 40\n"));
    cfg.engine_config
        .insert("DIE_AREA".into(), json!("0 0 100 100"));
    let mk = orfs_config_mk(&cfg, &handle(&root), "/s.sdc").unwrap();
    assert!(!mk.contains("CORE_UTILIZATION"), "{mk}");
    assert!(mk.contains("export DIE_AREA = 0 0 100 100\n"));
}

#[test]
fn config_mk_keeps_values_literal_and_rejects_what_it_cannot_write() {
    let root = std::env::temp_dir().join("orfs-cfg");
    let mut cfg = cfg_in(&root);
    cfg.engine_config
        .insert("X".into(), json!("$(shell touch /pwned) # note"));
    let mk = orfs_config_mk(&cfg, &handle(&root), "/s.sdc").unwrap();
    assert!(
        mk.contains("export X = $$(shell touch /pwned) \\# note\n"),
        "{mk}"
    );

    for (k, v) in [
        ("BAD NAME", json!(1)),
        ("1ST", json!(1)),
        ("OK", json!("a\nb")),
        ("OK", json!({"a": 1})),
        ("OK", json!(null)),
    ] {
        let mut cfg = cfg_in(&root);
        cfg.engine_config.insert(k.into(), v);
        assert!(
            orfs_config_mk(&cfg, &handle(&root), "/s.sdc").is_err(),
            "{k}"
        );
    }
    // A source outside the project cannot be seen by the Linux tools.
    let mut cfg = cfg_in(&root);
    cfg.design.sources = vec![std::env::temp_dir().join("elsewhere/a.v")];
    let err = orfs_config_mk(&cfg, &handle(&root), "/s.sdc").unwrap_err();
    assert!(err.to_string().contains("outside the project"), "{err}");
}

#[test]
fn sdc_converts_the_period_into_the_platform_unit() {
    let root = std::env::temp_dir().join("orfs-cfg");
    let sdc = orfs_sdc(&cfg_in(&root)).unwrap();
    assert!(sdc.contains("get_ports {clk}"), "{sdc}");
    assert!(
        sdc.contains("expr {0.38 * 1e-9 / [sta::time_ui_sta 1]}"),
        "{sdc}"
    );
    assert!(sdc.contains("create_clock -name clk -period $clk_period"));
    let mut bad = cfg_in(&root);
    bad.design.clock_port = "clk; exit".into();
    assert!(orfs_sdc(&bad).is_err());
    bad.design.clock_port = "clk".into();
    bad.design.clock_period_ns = 0.0;
    assert!(orfs_sdc(&bad).is_err());
}

// ------------------------------------------------------------------------------ the metrics

#[test]
fn synth_reports_no_timing_because_its_unit_is_unknown() {
    // Before the floorplan only the synthesis file exists.
    let only = tempfile::tempdir().unwrap();
    std::fs::copy(
        logs().join("1_synth.json"),
        only.path().join("1_synth.json"),
    )
    .unwrap();
    let m = stage_metrics(only.path(), 1);
    assert_eq!(m.area_um2, Some(1399.29));
    assert!((m.power_mw.unwrap() - 15.0205).abs() < 1e-6, "watts to mW");
    assert_eq!((m.wns_ns, m.tns_ns, m.whs_ns), (None, None, None));
}

#[test]
fn timing_is_converted_from_the_platform_unit_ps_to_ns() {
    let m = stage_metrics(logs(), 2);
    assert!((m.wns_ns.unwrap() - -0.0384081).abs() < 1e-9, "{m:?}");
    assert!((m.whs_ns.unwrap() - 0.0335913).abs() < 1e-9);
    assert!(
        (m.util_pct.unwrap() - 71.7143).abs() < 1e-4,
        "fraction to percent"
    );
    assert_eq!(m.area_um2, Some(1416.4));
    assert_eq!(m.extra["design__die__area"], json!(2372.57));
}

#[test]
fn route_and_finish_carry_the_confirmed_final_numbers() {
    let route = stage_metrics(logs(), 5);
    assert_eq!(route.wirelength_um, Some(50586.0));
    assert_eq!(route.drc_count, Some(0));
    assert_eq!(route.antenna_violations, Some(0));
    let fin = stage_metrics(logs(), 6);
    assert_eq!(fin.area_um2, Some(1420.4));
    assert!((fin.power_mw.unwrap() - 18.6241).abs() < 1e-6);
    assert!((fin.wns_ns.unwrap() - -0.00806993).abs() < 1e-9);
    assert!((fin.tns_ns.unwrap() - -0.0155697).abs() < 1e-9);
    assert!((fin.util_pct.unwrap() - 71.9165).abs() < 1e-4);
    // Placement's own prefix (`detailedplace__`) is read as the same keys.
    assert!(stage_metrics(logs(), 3).wns_ns.is_some());
    assert!(stage_metrics(logs(), 4).wns_ns.unwrap() > 0.0);
}

#[test]
fn metric_files_with_infinity_parse() {
    let m = parse_metrics_json(r#"{"a": Infinity, "b": -Infinity, "c": NaN, "d": 1.5}"#).unwrap();
    assert_eq!(m["d"], json!(1.5));
    assert!(m["a"].is_null());
    assert!(parse_metrics_json("not json").is_none());
    assert_eq!(time_unit_ns("1ps"), Some(1e-3));
    assert_eq!(time_unit_ns("1ns"), Some(1.0));
    assert_eq!(time_unit_ns("1parsec"), None);
}

// ------------------------------------------------------------------------------ diagnostics

#[test]
fn tool_messages_become_diagnostics() {
    let d = parse_diagnostic("[ERROR STA-0164] /x/y.lib line 1, syntax error").unwrap();
    assert_eq!(d.severity, Severity::Error);
    assert_eq!(d.code.as_deref(), Some("STA-0164"));
    assert_eq!(d.message, "/x/y.lib line 1, syntax error");
    let w = parse_diagnostic("[WARNING EST-0027] no estimated parasitics.").unwrap();
    assert_eq!(w.severity, Severity::Warning);
    assert_eq!(
        parse_diagnostic("ERROR: Module `\\foo' not found")
            .unwrap()
            .tool,
        "yosys"
    );
    for l in [
        "[INFO IFP-0103] x",
        "plain text",
        "make: *** [x] Error 1",
        "",
    ] {
        assert!(parse_diagnostic(l).is_none(), "{l}");
    }
}

#[test]
fn the_real_make_output_yields_each_warning_once() {
    let mut codes = std::collections::HashSet::new();
    let mut n = 0;
    for l in MAKE_OUTPUT.lines() {
        if let Some(d) = parse_diagnostic(l)
            && codes.insert((d.code, d.message))
        {
            n += 1;
        }
    }
    assert!((8..60).contains(&n), "{n}");
}

// ------------------------------------------------------------------------------ the flow

/// Replays the real run: for each `make <target>` it writes the stage's result files and
/// metric files into the run directory, and prints the real make output.
struct Replay {
    handle: WorkdirHandle,
    /// Targets seen, in order.
    targets: Mutex<Vec<String>>,
    fail_target: Option<&'static str>,
    cancel_target: Option<&'static str>,
    launches: Mutex<Vec<Vec<String>>>,
}

impl Replay {
    fn new(handle: WorkdirHandle) -> Self {
        Self {
            handle,
            targets: Mutex::new(Vec::new()),
            fail_target: None,
            cancel_target: None,
            launches: Mutex::new(Vec::new()),
        }
    }
}

impl MakeRunner for Replay {
    fn describe(&self) -> Result<String> {
        Ok("replay".into())
    }

    fn tools(&self) -> Result<ToolPaths> {
        Ok(ToolPaths {
            openroad: "/usr/local/bin/openroad".into(),
            yosys: "/usr/local/bin/yosys".into(),
            sta: None,
        })
    }

    fn run(&self, l: &MakeLaunch, _cancel: &CancelToken, sink: LineSink<'_>) -> Result<Output> {
        self.launches.lock().unwrap().push(l.args.clone());
        let target = l.args.last().unwrap().clone();
        self.targets.lock().unwrap().push(target.clone());
        let work = l
            .args
            .iter()
            .find_map(|a| a.strip_prefix("WORK_HOME="))
            .unwrap();
        let work = self.handle.linux_to_host(work).unwrap();
        let def = STEPS.iter().find(|s| s.target == target).unwrap();
        let base = |kind: &str| work.join(kind).join("asap7/aes_cipher_top/base");
        for kind in ["logs", "results", "reports"] {
            std::fs::create_dir_all(base(kind)).unwrap();
        }
        let fixture_logs = Path::new(LOGS);
        for e in std::fs::read_dir(fixture_logs).unwrap() {
            let name = e.unwrap().file_name().to_string_lossy().into_owned();
            if name.starts_with(&format!("{}_", def.stage))
                || (def.stage > 2 && name.starts_with("2_1_"))
            {
                std::fs::copy(fixture_logs.join(&name), base("logs").join(&name)).unwrap();
            }
        }
        let stem = format!("{}_{}", def.stage, def.id);
        std::fs::write(base("results").join(format!("{stem}.odb")), "odb").unwrap();
        if def.id == "finish" {
            std::fs::write(base("results").join("6_final.gds"), "gds").unwrap();
        }
        for line in MAKE_OUTPUT.lines().take(60) {
            sink(Stream::Stdout, line);
        }
        let fail = self.fail_target == Some(def.target);
        Ok(Output {
            exit_code: Some(i32::from(fail)),
            stdout: String::new(),
            stderr: String::new(),
            duration_ms: 1,
            timed_out: false,
            cancelled: self.cancel_target == Some(def.target),
        })
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    req: FlowRequest,
}

fn fixture(pdk: &str, class: PdkClass) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    std::fs::create_dir_all(root.join("rtl")).unwrap();
    std::fs::write(root.join("rtl/a.v"), "module aes_cipher_top; endmodule\n").unwrap();
    let mut req = sample_request_for(root.join("runs/flow/r1"), pdk, class);
    req.workdir = handle(&root);
    req.config = cfg_in(&root);
    req.config.pdk = pdk.into();
    req.config.pdk_class = class;
    req.config.design.sources = vec![root.join("rtl/a.v")];
    req.config
        .engine_config
        .insert(ORFS_DIR_KEY.into(), json!("/orfs"));
    Fixture {
        _dir: dir,
        root,
        req,
    }
}

fn run(
    runner: Arc<Replay>,
    req: FlowRequest,
    cancel: &CancelToken,
) -> (Vec<FlowEvent>, Result<FlowResult>) {
    let workdir: Arc<dyn LinuxWorkdir> = Arc::new(PassThrough::at("/work"));
    let flow = OrfsFlow::new(runner, workdir);
    let seen = Mutex::new(Vec::new());
    let r = flow.run(req, &|e| seen.lock().unwrap().push(e.clone()), cancel);
    (seen.into_inner().unwrap(), r)
}

fn finished(ev: &[FlowEvent]) -> Vec<(String, StepState)> {
    ev.iter()
        .filter_map(|e| match e {
            FlowEvent::StepFinished { id, state, .. } => Some((id.clone(), *state)),
            _ => None,
        })
        .collect()
}

#[test]
fn the_steps_are_the_six_make_targets() {
    let ids: Vec<_> = orfs_steps().into_iter().map(|s| s.id).collect();
    assert_eq!(
        ids,
        ["synth", "floorplan", "place", "cts", "route", "finish"]
    );
    assert!(orfs_steps().iter().all(|s| !s.optional));
}

/// CLAUDE.md rule 5: a Learning PDK result says it is not manufacturable, in the summary that
/// the human output prints and in `run.json`.
#[test]
fn a_learning_pdk_run_carries_the_banner_in_the_summary_and_in_run_json() {
    let f = fixture("asap7", PdkClass::Learning);
    let runner = Arc::new(Replay::new(f.req.workdir.clone()));
    let (events, result) = run(runner.clone(), f.req.clone(), &CancelToken::new());
    let result = result.unwrap();
    assert!(result.ok, "{}", result.summary);
    let banner = "Predictive PDK, not manufacturable";
    assert!(result.summary.contains(banner), "{}", result.summary);
    let run_json = result.to_run_json();
    assert!(run_json["summary"].as_str().unwrap().contains(banner));
    assert!(matches!(
        events.last(),
        Some(FlowEvent::FlowFinished { summary, ok: true, .. }) if summary.contains(banner)
    ));
    let text = serde_json::to_string(&run_json).unwrap().to_lowercase();
    assert!(
        !text.contains("tapeout") && !text.contains("manufacturing-ready"),
        "{text}"
    );
    assert!(!text.contains("tape-out"), "{text}");

    // The same events, step by step.
    assert_eq!(
        finished(&events)
            .iter()
            .map(|(_, s)| *s)
            .collect::<Vec<_>>(),
        [
            StepState::Ok,
            StepState::Warn, // setup slack of the floorplan is negative
            StepState::Warn,
            StepState::Ok,
            StepState::Warn,
            StepState::Warn
        ]
    );
    assert_eq!(
        *runner.targets.lock().unwrap(),
        ["synth", "floorplan", "place", "cts", "route", "finish"]
    );
    assert!(result.artifacts_of("gds")[0].is_file());
    assert_eq!(result.metrics.wirelength_um, Some(50586.0));
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("ODB-1220"))
    );
}

#[test]
fn make_gets_an_argument_vector_with_the_tools_and_work_dir() {
    let f = fixture("asap7", PdkClass::Learning);
    let runner = Arc::new(Replay::new(f.req.workdir.clone()));
    let (_, result) = run(runner.clone(), f.req.clone(), &CancelToken::new());
    result.unwrap();
    let first = runner.launches.lock().unwrap()[0].clone();
    assert_eq!(
        first,
        [
            "-C",
            "/orfs/flow",
            "DESIGN_CONFIG=/work/runs/flow/r1/config.mk",
            "WORK_HOME=/work/runs/flow/r1/orfs",
            "OPENROAD_EXE=/usr/local/bin/openroad",
            "YOSYS_EXE=/usr/local/bin/yosys",
            "synth"
        ]
    );
    for file in ["config.mk", "constraint.sdc", "reproduce.txt", "log.txt"] {
        assert!(f.root.join("runs/flow/r1").join(file).is_file(), "{file}");
    }
}

#[test]
fn a_failed_step_stops_the_run_and_later_steps_are_skipped() {
    let f = fixture("asap7", PdkClass::Learning);
    let mut runner = Replay::new(f.req.workdir.clone());
    runner.fail_target = Some("place");
    let runner = Arc::new(runner);
    let (events, result) = run(runner.clone(), f.req.clone(), &CancelToken::new());
    let result = result.unwrap();
    assert!(!result.ok);
    assert_eq!(result.failed_step().unwrap().id, "place");
    let states = finished(&events);
    assert_eq!(states[2], ("place".into(), StepState::Fail));
    assert!(states[3..].iter().all(|(_, s)| *s == StepState::Skipped));
    assert_eq!(runner.targets.lock().unwrap().len(), 3, "cts never started");
    assert!(result.summary.contains("step 'place' failed"));
    assert!(result.summary.contains("not manufacturable"));
    assert_eq!(result.errors(), 1);
}

#[test]
fn cancelling_ends_the_stream_with_a_cancelled_finish() {
    let f = fixture("asap7", PdkClass::Learning);
    let mut runner = Replay::new(f.req.workdir.clone());
    runner.cancel_target = Some("floorplan");
    let (events, result) = run(Arc::new(runner), f.req.clone(), &CancelToken::new());
    let result = result.unwrap();
    assert!(result.cancelled && !result.ok);
    assert!(matches!(
        events.last(),
        Some(FlowEvent::FlowFinished {
            cancelled: true,
            ..
        })
    ));
    let states = finished(&events);
    assert_eq!(states.len(), 6);
    assert!(states[1..].iter().all(|(_, s)| *s == StepState::Skipped));
}

#[test]
fn rerun_from_a_step_copies_the_earlier_results_and_runs_only_the_rest() {
    let f = fixture("asap7", PdkClass::Learning);
    let (_, first) = run(
        Arc::new(Replay::new(f.req.workdir.clone())),
        f.req.clone(),
        &CancelToken::new(),
    );
    first.unwrap();
    let mut req = f.req.clone();
    req.run_dir = f.root.join("runs/flow/r2");
    req.from_step = Some("cts".into());
    req.resume_from = Some(f.root.join("runs/flow/r1"));
    let runner = Arc::new(Replay::new(f.req.workdir.clone()));
    let (events, result) = run(runner.clone(), req, &CancelToken::new());
    let result = result.unwrap();
    assert!(result.ok, "{}", result.summary);
    assert_eq!(*runner.targets.lock().unwrap(), ["cts", "route", "finish"]);
    let states = finished(&events);
    assert!(states[..3].iter().all(|(_, s)| *s == StepState::Skipped));
    let res = f
        .root
        .join("runs/flow/r2/orfs/results/asap7/aes_cipher_top/base");
    assert!(res.join("3_place.odb").is_file(), "reused from r1");
    assert!(res.join("2_floorplan.odb").is_file());
    let logs = f
        .root
        .join("runs/flow/r2/orfs/logs/asap7/aes_cipher_top/base");
    assert!(
        logs.join("2_1_floorplan.json").is_file(),
        "time unit is known"
    );
}

#[test]
fn a_fabrication_pdk_is_refused_before_anything_starts() {
    let f = fixture("sky130A", PdkClass::Fab);
    let runner = Arc::new(Replay::new(f.req.workdir.clone()));
    let (events, result) = run(runner.clone(), f.req.clone(), &CancelToken::new());
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("not a learning PDK") && err.contains("LibreLane"),
        "{err}"
    );
    assert!(events.is_empty() && runner.targets.lock().unwrap().is_empty());
}

#[test]
fn without_a_pdk_install_or_orfs_dir_the_error_says_what_to_do() {
    let mut f = fixture("asap7", PdkClass::Learning);
    f.req.config.engine_config.clear();
    let runner = Arc::new(Replay::new(f.req.workdir.clone()));
    let err = run(runner, f.req.clone(), &CancelToken::new())
        .1
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("indie pdk install asap7") && err.contains("ORFS_DIR"),
        "{err}"
    );
}

#[test]
fn a_bad_request_is_an_error_before_any_event() {
    let mut f = fixture("asap7", PdkClass::Learning);
    f.req.from_step = Some("cts".into());
    let (events, result) = run(
        Arc::new(Replay::new(f.req.workdir.clone())),
        f.req.clone(),
        &CancelToken::new(),
    );
    assert!(result.unwrap_err().to_string().contains("resume_from"));
    assert!(events.is_empty());
}

#[test]
fn the_estimate_follows_the_measured_aes_peak_and_gt2n_asks_for_16_gb() {
    let root = std::env::temp_dir().join("orfs-ram");
    let cfg = cfg_in(&root);
    let e = ram_estimate(&cfg);
    assert!((2048..3072).contains(&e.minimum_mb), "{e:?}");
    let mut gt2n = cfg_in(&root);
    gt2n.pdk = "gt2n".into();
    assert!(ram_estimate(&gt2n).minimum_mb >= 16384);
}

/// The PDK manager installs ORFS platforms from `pdks.toml`'s pin; the flow's scripts must come
/// from the same revision, or `indie pdk install` + `indie flow` use mismatched files.
#[test]
fn the_pdk_catalog_pins_the_same_orfs_commit_as_the_flow() {
    assert_eq!(indie_pdk::Catalog::embedded().meta.orfs_commit, ORFS_COMMIT);
}
