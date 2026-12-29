//! Tests for the physical-design tools of task 6F, with a scripted flow (`FakeFlow`) so no Docker
//! or PDK is needed. The real-flow test is `#[ignore]`d at the end.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use indie_flow::fake::FakeFlow;
use indie_flow::librelane::{RamAssessment, RamEstimate, RamLevel};
use indie_flow::{FlowConfig, LinuxWorkdir, PassThrough};
use indie_project::Project;
use indie_toolhost::edit::apply_edit;
use indie_toolhost::{CancelToken, ProposedEdit, ToolHost, call_allowlisted};
use serde_json::{Map, Value, json};

use super::{call, empty_toolchain, snapshot, write};
use crate::Workspace;
use crate::flowrun::{FlowFactory, FlowSetup};
use crate::toolhost::IndieToolHost;

const BASE: &str = "[project]\nname = \"demo\"\ntop = \"counter\"\n\n[sources]\nrtl = [\"rtl/**/*.v\"]\n\n\
[pdk]\nname = \"sky130A\"\n\n[constraints]\n# the clock\nclock_port = \"clk\"\nclock_period_ns = 10.0\n\n\
[flow.config]\nFP_CORE_UTIL = 45 # keep it roomy\n";

/// A counter project with `[pdk]`, `[constraints]` and `[flow.config]`, plus `extra` at the end.
fn flow_ws(tmp: &Path, extra: &str) -> Workspace {
    let dir = tmp.join("p");
    indie_project::templates::create(&dir, "demo", "counter").unwrap();
    std::fs::write(dir.join("indie.toml"), format!("{BASE}{extra}")).unwrap();
    Workspace::with_toolchain(Project::load(&dir).unwrap(), empty_toolchain())
}

type Seen = Arc<Mutex<Vec<Map<String, Value>>>>;

/// A factory that runs `flow` and records the overrides it was asked for.
fn fake_factory(flow: FakeFlow) -> (FlowFactory, Seen) {
    let seen: Seen = Default::default();
    let log = seen.clone();
    let f: FlowFactory = Arc::new(move |project, overrides, cancel| {
        log.lock().unwrap().push(overrides.clone());
        let pdk = indie_pdk::Catalog::embedded().find("sky130A")?;
        let mut cfg = FlowConfig::from_project(project, pdk, None)?;
        if let Some(ns) = overrides.get("clock_period_ns").and_then(Value::as_f64) {
            cfg.design.clock_period_ns = ns;
        }
        let workdir = PassThrough::at(project.root().to_string_lossy().into_owned())
            .prepare(project, cancel)?;
        Ok(FlowSetup {
            recipe: None,
            flow: Box::new(flow.clone()),
            cfg,
            workdir,
            ram: RamAssessment {
                level: RamLevel::Ok,
                estimate: RamEstimate {
                    minimum_mb: 1,
                    recommended_mb: 1,
                    basis: String::new(),
                },
                limit: None,
                message: String::new(),
            },
        })
    });
    (f, seen)
}

fn host(ws: &Workspace, flow: FakeFlow) -> (IndieToolHost<'_>, Seen) {
    let (f, seen) = fake_factory(flow);
    (IndieToolHost::new(ws).with_flow_factory(f), seen)
}

const GPL_LOG: &str = "[INFO GPL-0006] Number of instances: 1000\n[ERROR GPL-0301] Utilization 113.594 % exceeds 100%.\nError: gpl.tcl, 88 GPL-0301\n";

fn lines(n: usize) -> String {
    (1..=n).map(|i| format!("line {i}\n")).collect()
}

// ---- run_flow ----

#[test]
fn run_flow_reports_a_failing_design_as_a_result_with_a_cause() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = flow_ws(tmp.path(), "");
    let (h, _) = host(
        &ws,
        FakeFlow::sample_failing_at(
            "OpenROAD.GlobalPlacement",
            "Utilization 113.594 % exceeds 100%.",
        ),
    );
    let r = call(&h, "run_flow", json!({}));
    assert!(!r.is_error, "{r:?}");
    assert_eq!(r.data.as_ref().unwrap()["ok"], false);
    assert_eq!(
        r.data.as_ref().unwrap()["failed_step"],
        "OpenROAD.GlobalPlacement"
    );
    assert!(r.content.contains("flow FAILED"), "{}", r.content);
    assert!(
        r.content.contains("Likely cause: The cells do not fit"),
        "{}",
        r.content
    );
    assert!(r.content.contains("Try FP_CORE_UTIL"), "{}", r.content);
    assert!(
        !r.content.contains("CORE_UTILIZATION:"),
        "ORFS names for a LibreLane project"
    );
    assert!(ws.project.root().join("runs/flow/latest").is_file());
}

#[test]
fn run_flow_honours_to_and_names_the_part_after_the_dot() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = flow_ws(tmp.path(), "");
    let (h, _) = host(&ws, FakeFlow::sample());
    let r = call(&h, "run_flow", json!({"to": "floorplan"}));
    assert!(!r.is_error, "{r:?}");
    assert_eq!(r.data.as_ref().unwrap()["ok"], true);
    let steps = r.data.as_ref().unwrap()["steps"]
        .as_array()
        .unwrap()
        .clone();
    let state = |id: &str| steps.iter().find(|s| s["id"] == id).unwrap()["state"].clone();
    assert_eq!(state("OpenROAD.Floorplan"), "ok");
    assert_eq!(state("OpenROAD.CTS"), "skipped");
    let bad = call(&h, "run_flow", json!({"to": "no_such_step"}));
    assert!(
        bad.is_error && bad.content.contains("could not run"),
        "{bad:?}"
    );
}

#[test]
fn run_flow_has_a_hard_run_budget() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = flow_ws(tmp.path(), "\n[agent]\nflow_max_runs = 2\n");
    let (h, seen) = host(&ws, FakeFlow::sample());
    for _ in 0..2 {
        assert!(!call(&h, "run_flow", json!({"to": "floorplan"})).is_error);
    }
    let r = call(&h, "run_flow", json!({}));
    assert!(r.is_error && r.content.contains("budget used up"), "{r:?}");
    assert_eq!(
        seen.lock().unwrap().len(),
        2,
        "the third run must not start"
    );
}

#[test]
fn run_flow_is_stopped_by_its_time_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = flow_ws(tmp.path(), "\n[agent]\nflow_timeout_s = 1\n");
    let (h, _) = host(&ws, FakeFlow::sample().with_delay(Duration::from_secs(30)));
    let t0 = std::time::Instant::now();
    let r = call(&h, "run_flow", json!({}));
    assert!(
        t0.elapsed() < Duration::from_secs(15),
        "took {:?}",
        t0.elapsed()
    );
    assert!(r.is_error && r.content.contains("time limit"), "{r:?}");
}

#[test]
fn a_learning_pdk_run_carries_the_banner_and_no_fabrication_wording() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = flow_ws(tmp.path(), "");
    // Same project, asap7: the fake factory above is sky130A, so build the learning one inline.
    let dir = tmp.path().join("p");
    let toml = std::fs::read_to_string(dir.join("indie.toml"))
        .unwrap()
        .replace("sky130A", "asap7");
    std::fs::write(dir.join("indie.toml"), toml).unwrap();
    let ws2 = Workspace::with_toolchain(Project::load(&dir).unwrap(), empty_toolchain());
    let f: FlowFactory = Arc::new(|project, _, cancel| {
        let pdk = indie_pdk::Catalog::embedded().find("asap7")?;
        let cfg = FlowConfig::from_project(project, pdk, None)?;
        let workdir = PassThrough::at(project.root().to_string_lossy().into_owned())
            .prepare(project, cancel)?;
        Ok(FlowSetup {
            recipe: None,
            flow: Box::new(FakeFlow::sample()),
            cfg,
            workdir,
            ram: RamAssessment {
                level: RamLevel::Ok,
                estimate: RamEstimate {
                    minimum_mb: 1,
                    recommended_mb: 1,
                    basis: String::new(),
                },
                limit: None,
                message: String::new(),
            },
        })
    });
    let h = IndieToolHost::new(&ws2).with_flow_factory(f);
    drop(ws);
    for (tool, input) in [("run_flow", json!({})), ("list_flow_steps", json!({}))] {
        let r = call(&h, tool, input);
        assert!(!r.is_error, "{r:?}");
        let text = r.content.to_lowercase();
        assert!(text.contains("not manufacturable"), "{tool}: {text}");
        for bad in [
            "tapeout",
            "tape-out",
            "manufacturing-ready",
            "ready for manufactur",
        ] {
            assert!(!text.contains(bad), "{tool}: {bad}");
        }
    }
}

// ---- list_flow_steps ----

#[test]
fn list_flow_steps_works_before_any_run_and_shows_states_after() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = flow_ws(tmp.path(), "");
    let (h, _) = host(&ws, FakeFlow::sample_failing_at("OpenROAD.CTS", "boom"));
    let r = call(&h, "list_flow_steps", json!({}));
    assert!(!r.is_error, "{r:?}");
    assert!(
        r.content.contains("librelane flow, 80 steps"),
        "{}",
        r.content
    );
    assert!(r.content.contains("OpenROAD.CTS"));
    assert!(r.data.as_ref().unwrap()["run_id"].is_null());
    call(&h, "run_flow", json!({}));
    let r = call(&h, "list_flow_steps", json!({}));
    let steps = r.data.as_ref().unwrap()["steps"]
        .as_array()
        .unwrap()
        .clone();
    let cts = steps.iter().find(|s| s["id"] == "OpenROAD.CTS").unwrap();
    assert_eq!(cts["state"], "fail");
    assert!(call(&h, "list_flow_steps", json!({"run_id": "19990101-000000"})).is_error);
}

// ---- read_step_log ----

fn flow_run_with_logs(ws: &Workspace, run: &str) -> std::path::PathBuf {
    let root = ws.project.root();
    write(
        root,
        &format!("runs/flow/{run}/run.json"),
        "{\"op\":\"flow\",\"ok\":false,\"summary\":\"x\",\"commands\":[],\"diagnostics\":[],\"metrics\":{},\"artifacts\":[]}",
    );
    write(
        root,
        &format!(
            "runs/flow/{run}/24-openroad-globalplacementskipio/openroad-globalplacementskipio.log"
        ),
        GPL_LOG,
    );
    write(
        root,
        &format!("runs/flow/{run}/12-openroad-staprepnr/nom_tt_025C_1v80/sta.log"),
        "sta tt\n",
    );
    write(
        root,
        &format!("runs/flow/{run}/12-openroad-staprepnr/nom_ss_100C_1v60/sta.log"),
        "sta ss\n",
    );
    write(
        root,
        &format!("runs/flow/{run}/28-openroad-globalplacement/openroad-globalplacement.log"),
        &lines(2000),
    );
    root.join("runs/flow").join(run)
}

#[test]
fn read_step_log_returns_the_tail_and_names_the_known_cause() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = flow_ws(tmp.path(), "");
    flow_run_with_logs(&ws, "20260101-000000");
    let h = IndieToolHost::new(&ws);
    let r = call(
        &h,
        "read_step_log",
        json!({"step": "GlobalPlacementSkipIO"}),
    );
    assert!(!r.is_error, "{r:?}");
    assert!(r.content.contains("GPL-0301"));
    assert!(
        r.content.contains("Likely cause: The cells do not fit"),
        "{}",
        r.content
    );
    assert_eq!(
        r.data.as_ref().unwrap()["known_causes"][0]["id"],
        "gpl-utilization-over-100"
    );
}

#[test]
fn read_step_log_is_capped_and_pages() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = flow_ws(tmp.path(), "");
    flow_run_with_logs(&ws, "20260101-000000");
    let h = IndieToolHost::new(&ws);
    let r = call(
        &h,
        "read_step_log",
        json!({"step": "OpenROAD.GlobalPlacement", "lines": 400}),
    );
    assert!(!r.is_error);
    assert!(r.content.len() < 20_000, "{} bytes", r.content.len());
    assert!(
        r.content.contains("line 2000") && !r.content.contains("line 1600\n"),
        "{}",
        &r.content[..200]
    );
    assert!(r.content.contains("[truncated: 1600 more lines]"));
    let r = call(
        &h,
        "read_step_log",
        json!({"step": "OpenROAD.GlobalPlacement", "lines": 3, "start_line": 10}),
    );
    assert!(
        r.content.contains("line 10\nline 11\nline 12"),
        "{}",
        r.content
    );
    assert!(r.content.contains("more lines after line 12"));
    assert!(call(&h, "read_step_log", json!({"step": "cts", "lines": 5000})).is_error);
}

#[test]
fn read_step_log_lists_several_logs_and_picks_one() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = flow_ws(tmp.path(), "");
    flow_run_with_logs(&ws, "20260101-000000");
    let h = IndieToolHost::new(&ws);
    let r = call(&h, "read_step_log", json!({"step": "OpenROAD.STAPrePNR"}));
    assert!(
        r.content.contains("other logs of this step"),
        "{}",
        r.content
    );
    let r = call(
        &h,
        "read_step_log",
        json!({"step": "OpenROAD.STAPrePNR", "file": "nom_tt_025C_1v80/sta.log"}),
    );
    assert!(!r.is_error && r.content.contains("sta tt"), "{r:?}");
    assert!(
        call(
            &h,
            "read_step_log",
            json!({"step": "OpenROAD.STAPrePNR", "file": "../../../indie.toml"})
        )
        .is_error
    );
}

#[test]
fn read_step_log_refuses_paths_and_unknown_things() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = flow_ws(tmp.path(), "");
    flow_run_with_logs(&ws, "20260101-000000");
    let h = IndieToolHost::new(&ws);
    for bad in [
        json!({"step": "../../etc/passwd"}),
        json!({"step": "OpenROAD.CTS", "run_id": "../../.."}),
        json!({"step": "OpenROAD.CTS", "run_id": "..\\x"}),
    ] {
        assert!(call(&h, "read_step_log", bad.clone()).is_error, "{bad}");
    }
    // A real step with no log in this run is a clear error, not an empty answer.
    let r = call(&h, "read_step_log", json!({"step": "OpenROAD.CTS"}));
    assert!(r.is_error && r.content.contains("no log"), "{r:?}");
}

// ---- compare_runs ----

#[test]
fn compare_runs_shows_better_and_worse_and_reads_only() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = flow_ws(tmp.path(), "");
    let root = ws.project.root();
    let rec = |wns: f64, ok: bool| {
        json!({"op":"flow","ok":ok,"summary":"s","commands":[],"diagnostics":[],"metrics":{"setup_ws_ns": wns, "wns_ns": wns},"artifacts":[]}).to_string()
    };
    write(
        root,
        "runs/flow/20260101-000000/run.json",
        &rec(-0.5, false),
    );
    write(root, "runs/flow/20260102-000000/run.json", &rec(0.8, true));
    let before = snapshot(root);
    let h = IndieToolHost::new(&ws);
    let r = call(
        &h,
        "compare_runs",
        json!({"a": "flow/latest~1", "b": "flow/latest"}),
    );
    assert!(!r.is_error, "{r:?}");
    assert!(r.content.contains("improved"), "{}", r.content);
    assert_eq!(snapshot(root), before);
    assert!(
        call(
            &h,
            "compare_runs",
            json!({"a": "flow/latest", "b": "../../outside"})
        )
        .is_error
    );
}

// ---- propose_config_change ----

fn proposal(r: &indie_toolhost::ToolResult) -> ProposedEdit {
    serde_json::from_value(r.data.clone().expect("data")).unwrap()
}

#[test]
fn propose_config_change_gives_a_diff_that_keeps_comments_and_writes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = flow_ws(tmp.path(), "");
    let before = snapshot(ws.project.root());
    let h = IndieToolHost::new(&ws);
    let r = call(
        &h,
        "propose_config_change",
        json!({
            "changes": [{"variable": "FP_CORE_UTIL", "value": "35"}, {"variable": "clock_period_ns", "value": "12.5"}, {"variable": "PL_TARGET_DENSITY_PCT", "value": "60"}],
            "rationale": "relax the clock and the density"
        }),
    );
    assert!(!r.is_error, "{r:?}");
    assert_eq!(snapshot(ws.project.root()), before, "must not write");
    let e = proposal(&r);
    assert_eq!(e.path, "indie.toml");
    assert!(
        e.new_content.contains("FP_CORE_UTIL = 35 # keep it roomy"),
        "{}",
        e.new_content
    );
    assert!(
        e.new_content.contains("# the clock") && e.new_content.contains("clock_period_ns = 12.5")
    );
    assert!(e.new_content.contains("PL_TARGET_DENSITY_PCT = 60"));
    assert!(r.content.contains("Nothing was written"));
    assert!(r.content.contains("reruns"), "{}", r.content);
    // The client applies it after approval, and the result is a valid manifest.
    apply_edit(ws.project.root(), &e).unwrap();
    let p = Project::load(ws.project.root()).unwrap();
    assert_eq!(p.manifest.constraints.unwrap().clock_period_ns, 12.5);
}

#[test]
fn propose_config_change_refuses_bad_names_values_and_derived_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = flow_ws(tmp.path(), "");
    let h = IndieToolHost::new(&ws);
    for (var, value, why) in [
        ("NOT_A_LIBRELANE_VARIABLE", "1", "unknown name"),
        ("FP_CORE_UTIL", "lots", "wrong type"),
        ("CLOCK_PERIOD", "5", "derived"),
        ("DESIGN_NAME", "x", "derived"),
        ("clock_period_ns", "-1", "negative period"),
        ("clock_period_ns", "fast", "not a number"),
        ("bad name;rm", "1", "not an identifier"),
        ("top", "a b", "bad module name"),
    ] {
        let r = call(
            &h,
            "propose_config_change",
            json!({"changes": [{"variable": var, "value": value}], "rationale": "x"}),
        );
        assert!(r.is_error, "{why}: {r:?}");
        assert!(r.data.is_none());
    }
    let r = call(
        &h,
        "propose_config_change",
        json!({"changes": [], "rationale": "x"}),
    );
    assert!(r.is_error);
    let r = call(
        &h,
        "propose_config_change",
        json!({"changes": [{"variable": "FP_CORE_UTIL", "value": "45"}], "rationale": "x"}),
    );
    assert!(
        r.is_error && r.content.contains("would not change"),
        "{r:?}"
    );
}

#[test]
fn propose_config_change_for_orfs_uses_the_orfs_variables() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("p");
    indie_project::templates::create(&dir, "demo", "counter").unwrap();
    std::fs::write(
        dir.join("indie.toml"),
        BASE.replace("sky130A", "asap7")
            .replace("FP_CORE_UTIL = 45", "CORE_UTILIZATION = 40"),
    )
    .unwrap();
    let ws = Workspace::with_toolchain(Project::load(&dir).unwrap(), empty_toolchain());
    let h = IndieToolHost::new(&ws);
    let ok = call(
        &h,
        "propose_config_change",
        json!({"changes": [{"variable": "CORE_UTILIZATION", "value": "30"}], "rationale": "roomier"}),
    );
    assert!(!ok.is_error, "{ok:?}");
    let bad = call(
        &h,
        "propose_config_change",
        json!({"changes": [{"variable": "FP_CORE_UTIL", "value": "30"}], "rationale": "x"}),
    );
    assert!(
        bad.is_error,
        "a LibreLane name must not pass for ORFS: {bad:?}"
    );
}

// ---- explore_config ----

#[test]
fn explore_config_is_off_by_default() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = flow_ws(tmp.path(), "");
    let (h, seen) = host(&ws, FakeFlow::sample());
    let r = call(
        &h,
        "explore_config",
        json!({"variants": [{"FP_CORE_UTIL": "40"}]}),
    );
    assert!(
        r.is_error && r.content.contains("explore_max_runs"),
        "{r:?}"
    );
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn explore_config_runs_within_budget_ranks_and_never_edits_indie_toml() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = flow_ws(tmp.path(), "\n[agent]\nexplore_max_runs = 2\n");
    let toml_before = std::fs::read(ws.project.root().join("indie.toml")).unwrap();
    let (h, seen) = host(&ws, FakeFlow::sample());
    let r = call(
        &h,
        "explore_config",
        json!({"to": "floorplan", "variants": [
            {"FP_CORE_UTIL": "30"}, {"FP_CORE_UTIL": "50", "clock_period_ns": "8"}, {"FP_CORE_UTIL": "20"}
        ]}),
    );
    assert!(!r.is_error, "{r:?}");
    assert_eq!(
        seen.lock().unwrap().len(),
        2,
        "only two runs are in the budget"
    );
    assert_eq!(seen.lock().unwrap()[1]["clock_period_ns"], 8.0);
    assert!(r.content.contains("1. ") && r.content.contains("2. "));
    assert!(
        r.content.contains("budget of 2 run(s) used up"),
        "{}",
        r.content
    );
    assert_eq!(
        r.data.as_ref().unwrap()["budget"],
        json!({"used": 2, "max": 2})
    );
    assert_eq!(
        std::fs::read(ws.project.root().join("indie.toml")).unwrap(),
        toml_before
    );
    // The budget is per host: a second call has nothing left.
    let again = call(
        &h,
        "explore_config",
        json!({"variants": [{"FP_CORE_UTIL": "40"}]}),
    );
    assert!(!again.is_error);
    assert_eq!(seen.lock().unwrap().len(), 2);
    assert!(again.content.contains("not run"), "{}", again.content);
}

#[test]
fn explore_config_validates_all_variants_before_it_runs_any() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = flow_ws(tmp.path(), "\n[agent]\nexplore_max_runs = 5\n");
    let (h, seen) = host(&ws, FakeFlow::sample());
    for bad in [
        json!({"variants": [{"FP_CORE_UTIL": "40"}, {"NOPE": "1"}]}),
        json!({"variants": [{"a": 1, "b": 2, "c": 3, "d": 4}]}),
        json!({"variants": []}),
        json!({"variants": [{"CLOCK_PERIOD": "3"}]}),
    ] {
        assert!(call(&h, "explore_config", bad.clone()).is_error, "{bad}");
    }
    assert!(seen.lock().unwrap().is_empty());
}

// ---- allowlist ----

#[test]
fn flow_tools_go_through_the_allowlist_and_a_cancelled_token() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = flow_ws(tmp.path(), "");
    let (h, seen) = host(&ws, FakeFlow::sample());
    let r = call_allowlisted(&h, "run_flow_unchecked", &json!({}), &CancelToken::new());
    assert!(r.is_error && r.content.contains("refused"));
    let cancel = CancelToken::new();
    cancel.cancel();
    let r = call_allowlisted(&h, "run_flow", &json!({}), &cancel);
    assert!(r.is_error && r.content.contains("cancelled"));
    assert!(seen.lock().unwrap().is_empty());
    for name in [
        "run_flow",
        "explore_config",
        "read_step_log",
        "list_flow_steps",
        "compare_runs",
        "propose_config_change",
    ] {
        assert!(h.specs().iter().any(|s| s.name == name), "{name}");
    }
}

// ---- real flow (needs Docker, an image with LibreLane and the PDKs) ----

/// The impossible clock, end to end with a scripted agent (no model):
/// run the spm design with a 0.2 ns clock, let the tools explain the failure and propose a
/// clock change, apply the proposal as the user would, rerun, and expect a pass.
///
/// `INDIE_DOCKER_IMAGE=indie-6a-iic:test INDIE_FLOW_PDK_ROOT=/foss/pdks \
///  cargo test -p indie-core impossible_clock -- --ignored --nocapture`
/// (about 7 minutes; set INDIE_FLOW_TEST_DIR to put the scratch project outside the target dir).
#[test]
#[ignore = "runs LibreLane twice in Docker"]
fn impossible_clock_is_fixed_by_the_agent_tools() {
    let base = std::env::var("INDIE_FLOW_TEST_DIR")
        .expect("INDIE_FLOW_TEST_DIR (a directory on a big drive)");
    let dir = Path::new(&base).join(format!("impossible-clock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let spm = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/golden/spm");
    for rel in ["indie.toml", "rtl/spm.v", "tb/spm_tb.v"] {
        write(&dir, rel, &std::fs::read_to_string(spm.join(rel)).unwrap());
    }
    let toml = std::fs::read_to_string(dir.join("indie.toml"))
        .unwrap()
        .replace("clock_period_ns = 10.0", "clock_period_ns = 0.2");
    std::fs::write(dir.join("indie.toml"), toml).unwrap();
    let ws = Workspace::open(&dir).unwrap();
    let h = IndieToolHost::new(&ws);
    let cancel = CancelToken::new();

    let first = call_allowlisted(&h, "run_flow", &json!({}), &cancel);
    println!("{}", first.content);
    assert!(!first.is_error, "{first:?}");
    assert_eq!(first.data.as_ref().unwrap()["ok"], false);
    let causes = first.data.as_ref().unwrap()["known_causes"]
        .as_array()
        .unwrap()
        .clone();
    assert!(
        causes.iter().any(|c| c["id"] == "setup-violations"),
        "{causes:?}"
    );

    // The agent reads the explanation's first suggestion on the clock and proposes it.
    let suggestion = causes
        .iter()
        .find(|c| c["id"] == "setup-violations")
        .unwrap()["suggestions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["variable"] == "clock_period_ns")
        .cloned()
        .expect("a clock suggestion");
    assert!(suggestion["change"].as_str().unwrap().contains("period"));
    let p = call_allowlisted(
        &h,
        "propose_config_change",
        &json!({
            "changes": [{"variable": "clock_period_ns", "value": "10"}], "rationale": "0.2 ns is far below what the design can do"
        }),
        &cancel,
    );
    assert!(!p.is_error, "{p:?}");
    apply_edit(&dir, &serde_json::from_value(p.data.unwrap()).unwrap()).unwrap();

    let ws = Workspace::open(&dir).unwrap();
    let h = IndieToolHost::new(&ws);
    let second = call_allowlisted(&h, "run_flow", &json!({}), &cancel);
    println!("{}", second.content);
    assert!(!second.is_error, "{second:?}");
    assert_eq!(
        second.data.as_ref().unwrap()["ok"],
        true,
        "{}",
        second.content
    );
    let cmp = call_allowlisted(
        &h,
        "compare_runs",
        &json!({"a": "flow/latest~1", "b": "flow/latest"}),
        &cancel,
    );
    println!("{}", cmp.content);
    assert!(cmp.content.contains("improved"));
}
