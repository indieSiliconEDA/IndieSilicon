use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;

use indie_exec::{Output, Stream};
use indie_pdk::PdkPaths;
use serde_json::{Value, json};

use super::*;
use crate::fake::sample_request_for;
use crate::workdir::PassThrough;
use indie_pdk::PdkClass;
use indie_tools::Diagnostic;

const REAL_METRICS: &str =
    include_str!("../../tests/fixtures/librelane/spm-sky130A-final-metrics.json");
const REAL_EVENTS: &str = include_str!("../../tests/fixtures/librelane/spm-from-cts-events.jsonl");

// ------------------------------------------------------------------------------- test doubles

type Launch = (Vec<(String, String)>, String, String);

/// Replays what a shim wrote, instead of starting one.
struct ScriptedRunner {
    lines: Vec<(Stream, String)>,
    exit_code: Option<i32>,
    cancelled: bool,
    launches: Mutex<Vec<Launch>>,
}

impl ScriptedRunner {
    fn new(lines: Vec<(Stream, String)>) -> Self {
        Self {
            lines,
            exit_code: Some(0),
            cancelled: false,
            launches: Mutex::new(Vec::new()),
        }
    }

    fn out(events: &[Value]) -> Self {
        Self::new(
            events
                .iter()
                .map(|e| (Stream::Stdout, e.to_string()))
                .collect(),
        )
    }
}

impl ShimRunner for ScriptedRunner {
    fn describe(&self) -> Result<String> {
        Ok("scripted".into())
    }

    fn run(
        &self,
        launch: &ShimLaunch,
        _cancel: &CancelToken,
        sink: LineSink<'_>,
    ) -> Result<Output> {
        self.launches.lock().unwrap().push((
            launch.env.clone(),
            launch.script.clone(),
            launch.request.clone(),
        ));
        for (s, l) in &self.lines {
            sink(*s, l);
        }
        Ok(Output {
            exit_code: self.exit_code,
            stdout: String::new(),
            stderr: String::new(),
            duration_ms: 1,
            timed_out: false,
            cancelled: self.cancelled,
        })
    }
}

/// A workdir that records what was synced back.
#[derive(Default)]
struct RecordingWorkdir {
    synced: Mutex<Vec<Vec<PathBuf>>>,
    pushed: Mutex<Vec<Vec<PathBuf>>>,
    fail: bool,
}

impl LinuxWorkdir for RecordingWorkdir {
    fn id(&self) -> &str {
        "recording"
    }
    fn prepare(&self, _p: &indie_project::Project, _c: &CancelToken) -> Result<WorkdirHandle> {
        unreachable!("tests build the handle themselves")
    }
    fn push(&self, _h: &WorkdirHandle, paths: &[PathBuf], _c: &CancelToken) -> Result<()> {
        self.pushed.lock().unwrap().push(paths.to_vec());
        Ok(())
    }
    fn sync_back(&self, _h: &WorkdirHandle, paths: &[PathBuf]) -> Result<()> {
        self.synced.lock().unwrap().push(paths.to_vec());
        if self.fail {
            bail!("rsync exploded");
        }
        Ok(())
    }
}

struct Setup {
    _dir: tempfile::TempDir,
    req: FlowRequest,
}

fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let run_dir = root.join("runs").join("flow").join("T1");
    std::fs::create_dir_all(&run_dir).unwrap();
    std::fs::create_dir_all(root.join("rtl")).unwrap();
    std::fs::write(root.join("rtl/top.v"), "module top; endmodule\n").unwrap();
    let mut req = sample_request_for(run_dir, "sky130A", PdkClass::Fab);
    req.workdir = WorkdirHandle {
        kind: "pass-through".into(),
        host_root: root.clone(),
        linux_root: "/work".into(),
    };
    req.config.std_cell_lib = "sky130_fd_sc_hd".into();
    req.config.design.sources = vec![root.join("rtl/top.v")];
    req.config.pdk_paths = Some(PdkPaths {
        pdk: "sky130A".into(),
        root: "/foss/pdks".into(),
        dir: "/foss/pdks/sky130A".into(),
        std_cell_lib: "sky130_fd_sc_hd".into(),
        liberty: Default::default(),
        lef: vec![],
        tech_lef: vec![],
        gds: vec![],
        verilog: vec![],
    });
    Setup { _dir: dir, req }
}

fn run_with(
    runner: ScriptedRunner,
    workdir: &Arc<RecordingWorkdir>,
    req: FlowRequest,
    cancel: &CancelToken,
) -> (Result<FlowResult>, Vec<FlowEvent>) {
    let flow = LibreLaneFlow::new(Arc::new(runner), workdir.clone());
    let seen = Mutex::new(Vec::new());
    let r = flow.run(req, &|e| seen.lock().unwrap().push(e.clone()), cancel);
    (r, seen.into_inner().unwrap())
}

fn shim_started(steps: &[&str]) -> Value {
    json!({"event":"flow_started","flow":"classic","run_dir":"/work/runs/flow/T1",
           "steps": steps.iter().map(|s| json!({"id":s,"name":s,"optional":false,"description":""})).collect::<Vec<_>>()})
}

// ------------------------------------------------------------------------------- the step list

#[test]
fn the_step_list_is_the_classic_flow_of_librelane_3_1() {
    let steps = classic_steps();
    assert_eq!(steps.len(), 80);
    let ids: HashSet<&str> = steps.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids.len(), 80, "ids are unique (LibreLane suffixes repeats)");
    assert_eq!(steps[0].id, "Verilator.Lint");
    assert_eq!(steps[79].id, "Misc.ReportManufacturability");
    for id in [
        "OpenROAD.CTS",
        "OpenROAD.STAMidPNR",
        "OpenROAD.STAMidPNR-1",
        "OpenROAD.STAMidPNR-3",
        "OpenROAD.CheckAntennas-1",
        "Magic.DRC",
        "Netgen.LVS",
    ] {
        assert!(ids.contains(id), "{id}");
    }
    let get = |id: &str| steps.iter().find(|s| s.id == id).unwrap();
    assert!(get("OpenROAD.CTS").optional, "RUN_CTS switches it off");
    assert!(!get("Yosys.Synthesis").optional);
    assert!(
        steps.iter().all(|s| !s.name.is_empty()),
        "every step has a display name"
    );
}

#[test]
fn step_ids_resolve_from_what_a_user_types() {
    let steps = classic_steps();
    assert_eq!(
        resolve_step_id(&steps, "OpenROAD.CTS").unwrap(),
        "OpenROAD.CTS"
    );
    assert_eq!(
        resolve_step_id(&steps, "openroad.cts").unwrap(),
        "OpenROAD.CTS"
    );
    assert_eq!(resolve_step_id(&steps, "cts").unwrap(), "OpenROAD.CTS");
    assert_eq!(
        resolve_step_id(&steps, "Synthesis").unwrap(),
        "Yosys.Synthesis"
    );
    assert_eq!(
        resolve_step_id(&steps, "stamidpnr-1").unwrap(),
        "OpenROAD.STAMidPNR-1"
    );
    assert_eq!(
        resolve_step_id(&steps, "stamidpnr").unwrap(),
        "OpenROAD.STAMidPNR"
    );
    assert_eq!(
        resolve_step_id(&steps, "stamid").unwrap_err().to_string(),
        "'stamid' is not a step of the LibreLane flow; did you mean OpenROAD.STAMidPNR, OpenROAD.STAMidPNR-1, OpenROAD.STAMidPNR-2, OpenROAD.STAMidPNR-3?"
    );
    // "DRC" is Magic.DRC and KLayout.DRC
    let e = resolve_step_id(&steps, "drc").unwrap_err().to_string();
    assert!(
        e.contains("several steps") && e.contains("Magic.DRC") && e.contains("KLayout.DRC"),
        "{e}"
    );
    let e = resolve_step_id(&steps, "nonsense").unwrap_err().to_string();
    assert!(e.contains("--list-steps"), "{e}");
}

// --------------------------------------------------------------------------------- the config

#[test]
fn gf180mcud_gets_its_klayout_drc_deck_with_feol_and_beol_on() {
    let s = setup();
    let mut cfg = s.req.config.clone();
    let c = librelane_config(&cfg, &s.req.workdir).unwrap();
    assert!(c.get("KLAYOUT_DRC_RUNSET").is_none(), "{}", cfg.pdk);
    cfg.pdk = "gf180mcuD".into();
    let c = librelane_config(&cfg, &s.req.workdir).unwrap();
    assert_eq!(
        c["KLAYOUT_DRC_RUNSET"],
        "pdk_dir::libs.tech/klayout/tech/drc/gf180mcu.drc"
    );
    assert_eq!(c["KLAYOUT_DRC_DEFINES"]["feol"], "true");
    assert_eq!(c["KLAYOUT_DRC_DEFINES"]["beol"], "true");
    cfg.engine_config
        .insert("KLAYOUT_DRC_RUNSET".into(), json!("dir::my.drc"));
    let c = librelane_config(&cfg, &s.req.workdir).unwrap();
    assert_eq!(
        c["KLAYOUT_DRC_RUNSET"], "dir::my.drc",
        "[flow.config] still wins"
    );
}

#[test]
fn the_librelane_config_comes_from_the_project_and_passthrough_wins() {
    let s = setup();
    let mut cfg = s.req.config.clone();
    cfg.design.include_dirs = vec![s.req.workdir.host_root.join("rtl/include")];
    cfg.engine_config.insert("FP_CORE_UTIL".into(), json!(40));
    cfg.engine_config.insert("CLOCK_PERIOD".into(), json!(8.0));
    cfg.engine_config
        .insert("pdk::sky130*".into(), json!({"FP_CORE_UTIL": 30}));
    let c = librelane_config(&cfg, &s.req.workdir).unwrap();
    assert_eq!(c["meta"], json!({"version": 2}));
    assert_eq!(c["DESIGN_NAME"], "top");
    assert_eq!(c["VERILOG_FILES"], json!(["/work/rtl/top.v"]));
    assert_eq!(c["VERILOG_INCLUDE_DIRS"], json!(["/work/rtl/include"]));
    assert_eq!(c["CLOCK_PORT"], "clk");
    assert_eq!(
        c["CLOCK_PERIOD"],
        json!(8.0),
        "[flow.config] overrides [constraints]"
    );
    assert_eq!(c["FP_CORE_UTIL"], 40);
    assert_eq!(c["pdk::sky130*"], json!({"FP_CORE_UTIL": 30}));

    cfg.design.sources = vec![std::env::temp_dir().join("elsewhere.v")];
    let e = librelane_config(&cfg, &s.req.workdir)
        .unwrap_err()
        .to_string();
    assert!(e.contains("outside the project"), "{e}");
}

// ------------------------------------------------------------------------- guards and planning

#[test]
fn learning_pdks_are_refused_before_anything_is_written() {
    let s = setup();
    let mut req = s.req.clone();
    req.config.pdk = "asap7".into();
    req.config.pdk_class = PdkClass::Learning;
    req.config.engine = EngineKind::Orfs;
    let w = Arc::new(RecordingWorkdir::default());
    let (r, events) = run_with(
        ScriptedRunner::out(&[]),
        &w,
        req.clone(),
        &CancelToken::new(),
    );
    assert!(events.is_empty());
    let msg = r.unwrap_err().to_string();
    assert!(msg.contains("engine is orfs"), "{msg}");

    req.config.engine = EngineKind::Librelane;
    let (r, _) = run_with(
        ScriptedRunner::out(&[]),
        &w,
        req.clone(),
        &CancelToken::new(),
    );
    let msg = r.unwrap_err().to_string();
    assert!(
        msg.contains("learning PDK") && msg.contains("OpenROAD-flow-scripts"),
        "{msg}"
    );
    let lower = msg.to_lowercase();
    assert!(!lower.contains("tapeout") && !lower.contains("manufacturing-ready"));
    assert!(
        !req.run_dir.join("config.json").exists(),
        "nothing written for a refused run"
    );
}

#[test]
fn bad_requests_fail_before_the_first_event_and_before_any_file() {
    let s = setup();
    let w = Arc::new(RecordingWorkdir::default());
    let mut req = s.req.clone();
    req.from_step = Some("OpenROAD.CTS".into()); // no resume_from
    let (r, events) = run_with(ScriptedRunner::out(&[]), &w, req, &CancelToken::new());
    assert!(r.unwrap_err().to_string().contains("resume_from"));
    assert!(events.is_empty());

    let mut req = s.req.clone();
    req.skip = vec!["Yosys.Synthesis".into()];
    let (r, _) = run_with(ScriptedRunner::out(&[]), &w, req, &CancelToken::new());
    assert!(r.unwrap_err().to_string().contains("not optional"));

    let mut req = s.req.clone();
    req.config.pdk_paths = None;
    let (r, _) = run_with(ScriptedRunner::out(&[]), &w, req, &CancelToken::new());
    assert!(
        r.unwrap_err()
            .to_string()
            .contains("indie pdk install sky130A")
    );
    assert!(!s.req.run_dir.join("request.json").exists());
}

// ------------------------------------------------------------------------------------ a run

#[test]
fn a_run_writes_its_inputs_maps_events_and_builds_the_result() {
    let s = setup();
    let events = [
        shim_started(&["Yosys.Synthesis", "OpenROAD.CTS"]),
        json!({"event":"step_started","id":"Yosys.Synthesis"}),
        json!({"event":"step_log","id":"Yosys.Synthesis","line":"reading design"}),
        json!({"event":"artifact","id":"Yosys.Synthesis","kind":"netlist",
               "path":"/work/runs/flow/T1/06-yosys-synthesis/top.nl.v"}),
        json!({"event":"artifact","id":"Yosys.Synthesis","kind":"netlist","path":"/tmp/outside.v"}),
        json!({"event":"diagnostic","id":"Yosys.Synthesis","diagnostic":
               {"severity":"warning","tool":"verilator","file":"/work/rtl/top.v","line":3,"message":"w"}}),
        json!({"event":"diagnostic","id":"Yosys.Synthesis","diagnostic":
               {"severity":"warning","tool":"x","file":"/elsewhere/a.v","message":"outside file"}}),
        json!({"event":"step_finished","id":"Yosys.Synthesis","state":"ok","duration_ms":5,
               "metrics":{"extra":{"design__instance__area":3019.1456,"design__instance__count":254}}}),
        json!({"event":"step_started","id":"OpenROAD.CTS"}),
        json!({"event":"step_finished","id":"OpenROAD.CTS","state":"warn","duration_ms":7,
               "metrics":{"extra":{"design__instance__area":6681.41,"design__instance__area__stdcell":4722.03,
                                    "design__instance__utilization":0.706742,"timing__setup__ws":4.69,
                                    "power__total":0.00167,"ir__drop__worst":0.000673,
                                    "timing__setup_r2r__ws":"inf"}}}),
        json!({"event":"flow_finished","ok":true,"cancelled":false,"summary":"flow complete"}),
    ];
    // the metrics file the run leaves behind (the shim's run dir was synced back)
    let final_dir = s.req.run_dir.join("final");
    std::fs::create_dir_all(&final_dir).unwrap();
    std::fs::write(final_dir.join("metrics.json"), "{}").unwrap();

    let w = Arc::new(RecordingWorkdir::default());
    let (result, seen) = run_with(
        ScriptedRunner::out(&events),
        &w,
        s.req.clone(),
        &CancelToken::new(),
    );
    let result = result.unwrap();

    // inputs, left in the run directory
    let dir = &s.req.run_dir;
    let cfg: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("config.json")).unwrap()).unwrap();
    assert_eq!(cfg["VERILOG_FILES"], json!(["/work/rtl/top.v"]));
    let req_json: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("request.json")).unwrap()).unwrap();
    assert_eq!(req_json["config"], "/work/runs/flow/T1/config.json");
    assert_eq!(req_json["run_dir"], "/work/runs/flow/T1");
    assert_eq!(req_json["pdk_root"], "/foss/pdks");
    assert_eq!(req_json["pdk"], "sky130A");
    assert_eq!(req_json["design_dir"], "/work");
    assert_eq!(req_json["version"], 1);
    assert!(req_json["from"].is_null() && req_json["resume_from"].is_null());
    let repro = std::fs::read_to_string(dir.join("reproduce.txt")).unwrap();
    assert!(
        repro.contains("--manual-pdk --pdk-root /foss/pdks --pdk sky130A --scl sky130_fd_sc_hd")
    );
    let shim = std::fs::read_to_string(dir.join("shim/indie_shim/librelane_runner.py")).unwrap();
    assert!(!shim.contains('\r') && shim.contains("Step.start"));
    assert!(dir.join("shim/run_librelane.py").is_file());

    // events: the shim's, with host paths and mapped metrics, FlowFinished last
    assert!(
        matches!(seen.first(), Some(FlowEvent::FlowStarted { flow, run_dir, steps })
        if flow == "librelane" && *run_dir == s.req.run_dir && steps.len() == 2)
    );
    assert!(matches!(
        seen.last(),
        Some(FlowEvent::FlowFinished {
            ok: true,
            cancelled: false,
            ..
        })
    ));
    let artifacts: Vec<_> = seen
        .iter()
        .filter_map(|e| match e {
            FlowEvent::Artifact { kind, path, .. } => Some((kind.as_str(), path.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        artifacts[0],
        (
            "netlist",
            s.req.run_dir.join("06-yosys-synthesis").join("top.nl.v")
        )
    );
    assert!(
        !artifacts.iter().any(|(_, p)| p.ends_with("outside.v")),
        "an artifact outside the workdir is dropped"
    );
    assert_eq!(
        artifacts.last().unwrap(),
        &("metrics", final_dir.join("metrics.json"))
    );
    let diags: Vec<&Diagnostic> = seen
        .iter()
        .filter_map(|e| match e {
            FlowEvent::Diagnostic { diagnostic, .. } => Some(diagnostic),
            _ => None,
        })
        .collect();
    assert_eq!(
        diags[0].file.as_deref(),
        Some(s.req.workdir.host_root.join("rtl/top.v").as_path())
    );
    assert_eq!(
        diags[1].file, None,
        "a file outside the workdir is dropped, the message stays"
    );

    // metrics: only what changed per step, mapped to the normalised keys and units
    let fin: Vec<&FlowMetrics> = seen
        .iter()
        .filter_map(|e| match e {
            FlowEvent::StepFinished { metrics, .. } => Some(metrics),
            _ => None,
        })
        .collect();
    assert_eq!(fin[0].area_um2, Some(3019.1456), "pre-floorplan fallback");
    assert_eq!(fin[0].extra["design__instance__count"], json!(254));
    assert_eq!(
        fin[1].area_um2,
        Some(4722.03),
        "standard-cell area once it exists"
    );
    assert!((fin[1].util_pct.unwrap() - 70.6742).abs() < 1e-9);
    assert_eq!(fin[1].wns_ns, Some(4.69));
    assert!((fin[1].power_mw.unwrap() - 1.67).abs() < 1e-9);
    assert!((fin[1].ir_drop_mv.unwrap() - 0.673).abs() < 1e-9);
    assert!(
        !fin[1].extra.contains_key("design__instance__count"),
        "unchanged, so not repeated"
    );
    assert_eq!(result.metrics.area_um2, Some(4722.03));

    // the result agrees with the stream
    assert!(result.ok && !result.cancelled);
    assert_eq!(result.flow, "librelane");
    assert_eq!(result.pdk, "sky130A");
    assert_eq!(result.steps.len(), 2);
    assert_eq!(result.steps[1].state, StepState::Warn);
    assert_eq!(result.artifacts_of("netlist").len(), 1);
    assert_eq!(result.artifacts_of("metrics").len(), 1);

    // the shim's log lines went to log.txt
    let log = std::fs::read_to_string(dir.join("log.txt")).unwrap();
    assert!(log.contains("[Yosys.Synthesis] reading design"), "{log}");
}

#[test]
fn the_shim_is_started_with_env_and_linux_paths() {
    let s = setup();
    let runner = Arc::new(ScriptedRunner::out(&[
        shim_started(&["Yosys.Synthesis"]),
        json!({"event":"flow_finished","ok":true,"cancelled":false,"summary":"x"}),
    ]));
    struct Shared(Arc<ScriptedRunner>);
    impl ShimRunner for Shared {
        fn describe(&self) -> Result<String> {
            self.0.describe()
        }
        fn run(&self, l: &ShimLaunch, c: &CancelToken, s: LineSink<'_>) -> Result<Output> {
            self.0.run(l, c, s)
        }
    }
    let flow = LibreLaneFlow::new(
        Arc::new(Shared(runner.clone())),
        Arc::new(RecordingWorkdir::default()),
    );
    flow.run(s.req.clone(), &|_| {}, &CancelToken::new())
        .unwrap();
    let launches = runner.launches.lock().unwrap();
    assert_eq!(launches.len(), 1);
    let (env, script, request) = &launches[0];
    assert_eq!(
        env,
        &vec![("PDK_ROOT".to_string(), "/foss/pdks".to_string())]
    );
    assert_eq!(script, "/work/runs/flow/T1/shim/run_librelane.py");
    assert_eq!(request, "/work/runs/flow/T1/request.json");
}

#[test]
fn from_and_skip_reach_the_shim_as_linux_paths_and_ids() {
    let s = setup();
    let prev = s.req.workdir.host_root.join("runs/flow/T0");
    std::fs::create_dir_all(&prev).unwrap();
    let mut req = s.req.clone();
    req.from_step = Some("OpenROAD.CTS".into());
    req.to_step = Some("OpenROAD.DetailedRouting".into());
    req.skip = vec!["OpenROAD.RCX".into()];
    req.resume_from = Some(prev);
    let events = [
        shim_started(&["a"]),
        json!({"event":"flow_finished","ok":true,"cancelled":false,"summary":"x"}),
    ];
    let w = Arc::new(RecordingWorkdir::default());
    let (r, _) = run_with(
        ScriptedRunner::out(&events),
        &w,
        req.clone(),
        &CancelToken::new(),
    );
    r.unwrap();
    let v: Value =
        serde_json::from_str(&std::fs::read_to_string(req.run_dir.join("request.json")).unwrap())
            .unwrap();
    assert_eq!(v["from"], "OpenROAD.CTS");
    assert_eq!(v["to"], "OpenROAD.DetailedRouting");
    assert_eq!(v["skip"], json!(["OpenROAD.RCX"]));
    assert_eq!(v["resume_from"], "/work/runs/flow/T0");
}

// ----------------------------------------------------------------------------- failure paths

#[test]
fn a_failed_step_is_a_result_not_an_error() {
    let s = setup();
    let events = [
        shim_started(&["Yosys.Synthesis", "OpenROAD.CTS", "Checker.SetupViolations"]),
        json!({"event":"step_started","id":"Yosys.Synthesis"}),
        json!({"event":"step_finished","id":"Yosys.Synthesis","state":"ok","duration_ms":1}),
        json!({"event":"step_started","id":"OpenROAD.CTS"}),
        json!({"event":"diagnostic","id":"OpenROAD.CTS","diagnostic":{"severity":"error","tool":"openroad",
               "code":"OpenROAD.CTS","message":"CTS: subprocess failed\n--- last lines of /work/runs/flow/T1/35-openroad-cts/openroad-cts.log ---\n[ERROR CTS-0001] boom",
               "file":"/work/runs/flow/T1/35-openroad-cts/openroad-cts.log"}}),
        json!({"event":"step_finished","id":"OpenROAD.CTS","state":"fail","duration_ms":2}),
        json!({"event":"step_finished","id":"Checker.SetupViolations","state":"skipped","duration_ms":0}),
        json!({"event":"flow_finished","ok":false,"cancelled":false,"summary":"step OpenROAD.CTS failed"}),
    ];
    let w = Arc::new(RecordingWorkdir::default());
    let (r, seen) = run_with(
        ScriptedRunner::out(&events),
        &w,
        s.req.clone(),
        &CancelToken::new(),
    );
    let r = r.unwrap();
    assert!(!r.ok);
    assert_eq!(r.failed_step().unwrap().id, "OpenROAD.CTS");
    let d = failure_diagnostic(&r).unwrap();
    assert!(d.message.contains("[ERROR CTS-0001] boom"));
    assert_eq!(
        d.file.as_deref(),
        Some(
            s.req
                .run_dir
                .join("35-openroad-cts")
                .join("openroad-cts.log")
                .as_path()
        )
    );
    assert_eq!(r.summary, "step OpenROAD.CTS failed");
    assert!(matches!(
        seen.last(),
        Some(FlowEvent::FlowFinished { ok: false, .. })
    ));
}

#[test]
fn a_shim_that_dies_mid_run_fails_the_run_and_closes_the_stream() {
    let s = setup();
    let mut lines: Vec<(Stream, String)> = [
        shim_started(&["Yosys.Synthesis", "OpenROAD.CTS"]),
        json!({"event":"step_started","id":"Yosys.Synthesis"}),
        json!({"event":"step_finished","id":"Yosys.Synthesis","state":"ok","duration_ms":1}),
        json!({"event":"step_started","id":"OpenROAD.CTS"}),
    ]
    .iter()
    .map(|e| (Stream::Stdout, e.to_string()))
    .collect();
    lines.push((Stream::Stderr, "Traceback (most recent call last):".into()));
    lines.push((Stream::Stderr, "MemoryError".into()));
    let mut runner = ScriptedRunner::new(lines);
    runner.exit_code = Some(137);
    let w = Arc::new(RecordingWorkdir::default());
    let (r, seen) = run_with(runner, &w, s.req.clone(), &CancelToken::new());
    let r = r.unwrap();
    assert!(!r.ok && !r.cancelled);
    assert!(
        r.summary.contains("137")
            && r.summary.contains("during OpenROAD.CTS")
            && r.summary.contains("MemoryError"),
        "{}",
        r.summary
    );
    assert!(matches!(
        seen.last(),
        Some(FlowEvent::FlowFinished { ok: false, .. })
    ));
    // the open step is closed, never left running
    assert_eq!(r.steps[1].state, StepState::Skipped);
    assert!(
        std::fs::read_to_string(s.req.run_dir.join("log.txt"))
            .unwrap()
            .contains("[shim] MemoryError")
    );
}

#[test]
fn no_events_at_all_is_could_not_run_with_the_stderr_text() {
    let s = setup();
    let mut runner = ScriptedRunner::new(vec![(
        Stream::Stderr,
        "indie-shim: LibreLane is not installed for /usr/bin/python3".into(),
    )]);
    runner.exit_code = Some(3);
    let w = Arc::new(RecordingWorkdir::default());
    let (r, seen) = run_with(runner, &w, s.req.clone(), &CancelToken::new());
    let e = r.unwrap_err().to_string();
    assert!(
        e.contains("no events")
            && e.contains("exit code Some(3)")
            && e.contains("LibreLane is not installed"),
        "{e}"
    );
    assert!(seen.is_empty());
}

#[test]
fn cancelling_ends_with_a_cancelled_flow_and_no_step_left_open() {
    let s = setup();
    let mut runner = ScriptedRunner::out(&[
        shim_started(&["Yosys.Synthesis", "OpenROAD.CTS"]),
        json!({"event":"step_started","id":"Yosys.Synthesis"}),
    ]);
    runner.cancelled = true;
    runner.exit_code = None;
    let w = Arc::new(RecordingWorkdir::default());
    let cancel = CancelToken::new();
    cancel.cancel();
    let (r, seen) = run_with(runner, &w, s.req.clone(), &cancel);
    let r = r.unwrap();
    assert!(r.cancelled && !r.ok);
    assert!(r.steps.iter().all(|st| st.state == StepState::Skipped));
    assert!(matches!(
        seen.last(),
        Some(FlowEvent::FlowFinished {
            cancelled: true,
            ok: false,
            ..
        })
    ));

    // cancelled before the shim said anything: the client still gets a whole stream
    let mut runner = ScriptedRunner::out(&[]);
    runner.cancelled = true;
    let (r, seen) = run_with(runner, &w, s.req.clone(), &cancel);
    let r = r.unwrap();
    assert!(r.cancelled);
    assert!(
        matches!(seen.first(), Some(FlowEvent::FlowStarted { steps, .. }) if steps.len() == 80)
    );
    assert!(matches!(
        seen.last(),
        Some(FlowEvent::FlowFinished {
            cancelled: true,
            ..
        })
    ));
}

#[test]
fn protocol_drift_and_sync_failures_fail_the_run_loudly() {
    let s = setup();
    let events = [
        shim_started(&["Yosys.Synthesis"]),
        json!({"event":"teleport"}),
        json!({"event":"flow_finished","ok":true,"cancelled":false,"summary":"flow complete"}),
    ];
    let w = Arc::new(RecordingWorkdir::default());
    let (r, _) = run_with(
        ScriptedRunner::out(&events),
        &w,
        s.req.clone(),
        &CancelToken::new(),
    );
    let r = r.unwrap();
    assert!(
        !r.ok,
        "a run with unreadable events is not reported as clean"
    );
    assert!(
        r.summary.contains("not understood") && r.summary.contains("teleport"),
        "{}",
        r.summary
    );

    let w = Arc::new(RecordingWorkdir {
        fail: true,
        ..Default::default()
    });
    let events = [
        shim_started(&["Yosys.Synthesis"]),
        json!({"event":"flow_finished","ok":true,"cancelled":false,"summary":"flow complete"}),
    ];
    let (r, _) = run_with(
        ScriptedRunner::out(&events),
        &w,
        s.req.clone(),
        &CancelToken::new(),
    );
    let r = r.unwrap();
    assert!(
        !r.ok && r.summary.contains("rsync exploded"),
        "{}",
        r.summary
    );
}

#[test]
fn the_run_directory_is_synced_back_after_every_run_including_failed_ones() {
    let s = setup();
    for finish in [
        json!({"event":"flow_finished","ok":true,"cancelled":false,"summary":"x"}),
        json!({"event":"flow_finished","ok":false,"cancelled":false,"summary":"x"}),
    ] {
        let wd = Arc::new(RecordingWorkdir::default());
        let flow = LibreLaneFlow::new(
            Arc::new(ScriptedRunner::out(&[shim_started(&["a"]), finish])),
            wd.clone(),
        );
        flow.run(s.req.clone(), &|_| {}, &CancelToken::new())
            .unwrap();
        assert_eq!(
            wd.synced.lock().unwrap().as_slice(),
            &[vec![PathBuf::from("runs").join("flow").join("T1")]]
        );
        // The generated inputs are pushed before the shim starts (a copying workdir needs them).
        assert_eq!(
            wd.pushed.lock().unwrap().as_slice(),
            &[vec![PathBuf::from("runs").join("flow").join("T1")]]
        );
    }
    // PassThrough accepts exactly that relative path
    let handle = s.req.workdir.clone();
    PassThrough::docker()
        .sync_back(&handle, &[PathBuf::from("runs/flow/T1")])
        .unwrap();
}

// ----------------------------------------------------------------- real LibreLane output

#[test]
fn metrics_map_against_the_real_sky130_spm_run() {
    // LibreLane's metrics.json has bare `Infinity` values, which are not JSON.
    let raw: Map<String, Value> = serde_json::from_str(
        &REAL_METRICS
            .replace("-Infinity", "\"-inf\"")
            .replace("Infinity", "\"inf\""),
    )
    .unwrap();
    let m = map_raw_metrics(&raw);
    // Every one of these names and units was checked against LibreLane 3.1.0.dev6 on sky130A.
    assert_eq!(m.area_um2, Some(4722.03), "design__instance__area__stdcell");
    assert!(
        (m.util_pct.unwrap() - 70.6742).abs() < 1e-6,
        "a fraction in LibreLane"
    );
    assert!(
        (m.wns_ns.unwrap() - 4.693073618113689).abs() < 1e-12,
        "worst over all corners"
    );
    assert_eq!(m.tns_ns, Some(0.0));
    assert!((m.whs_ns.unwrap() - 0.10431400483102461).abs() < 1e-12);
    assert_eq!(m.wirelength_um, Some(5238.0));
    assert_eq!(m.drc_count, Some(0));
    assert_eq!(m.antenna_violations, Some(0));
    assert!(
        (m.power_mw.unwrap() - 1.671518082730472).abs() < 1e-9,
        "watts in LibreLane"
    );
    assert!(
        (m.ir_drop_mv.unwrap() - 0.673).abs() < 1e-9,
        "volts in LibreLane"
    );
    assert_eq!(m.extra["magic__drc_error__count"], json!(0));
    assert_eq!(m.extra["design__instance__count"], json!(901));
    assert!(LIBRELANE_METRICS.iter().all(|r| r.confirmed));
    for row in LIBRELANE_METRICS {
        assert!(
            raw.contains_key(row.source),
            "{} is a real metric name",
            row.source
        );
    }
}

#[test]
fn a_real_event_stream_replays_into_a_complete_result() {
    // 324 lines of the shim's output for a real `--from OpenROAD.CTS` run of spm on sky130A
    // (logs, diagnostics and report artifacts thinned to two per step and kind).
    let s = setup();
    let lines: Vec<(Stream, String)> = REAL_EVENTS
        .lines()
        .map(|l| l.replace("/work/runs/flow/T3", "/work/runs/flow/T1"))
        .map(|l| (Stream::Stdout, l))
        .collect();
    let (r, seen) = run_with(
        ScriptedRunner::new(lines),
        &Arc::new(RecordingWorkdir::default()),
        s.req.clone(),
        &CancelToken::new(),
    );
    let r = r.unwrap();
    assert!(r.ok, "{}", r.summary);
    assert_eq!(r.steps.len(), 80);
    let ran: Vec<&str> = r
        .steps
        .iter()
        .filter(|st| st.state != StepState::Skipped)
        .map(|st| st.id.as_str())
        .collect();
    assert_eq!(ran.first(), Some(&"OpenROAD.CTS"), "nothing before CTS ran");
    assert!(ran.contains(&"Netgen.LVS") && ran.contains(&"Magic.DRC"));
    // events keep the shim's order: started before finished, one open at a time
    let mut open: Option<&str> = None;
    for e in &seen {
        match e {
            FlowEvent::StepStarted { id } => {
                assert!(open.is_none(), "{id} started while {open:?} was open");
                open = Some(id);
            }
            FlowEvent::StepFinished { id, state, .. } if *state != StepState::Skipped => {
                assert_eq!(open, Some(id.as_str()));
                open = None;
            }
            _ => {}
        }
    }
    assert!(r.metrics.wns_ns.is_some() && r.metrics.area_um2.is_some());
    assert_eq!(r.metrics.drc_count, Some(0));
    assert_eq!(r.metrics.extra["klayout__drc_error__count"], json!(0));
    assert!(!r.artifacts_of("gds").is_empty());
    assert!(!r.artifacts_of("report_sta").is_empty());
    assert!(!r.artifacts_of("report_drc").is_empty());
    assert!(!r.artifacts_of("report_lvs").is_empty());
    assert!(
        r.artifacts_of("gds")
            .iter()
            .all(|p| p.starts_with(&s.req.run_dir))
    );
}
