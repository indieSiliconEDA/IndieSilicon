//! `indie flow` against a real OpenROAD-flow-scripts (task 6B). `#[ignore]`d: needs Docker, the
//! engine image and an ORFS checkout, and takes about ten minutes.
//!
//!   INDIE_DOCKER_IMAGE=indie-engine:local   the engine image (OpenROAD 26Q4, Yosys, KLayout)
//!   INDIE_ORFS_DIR=F:\IndieSilicon-downloads\orfs\src
//!       a checkout of OpenROAD-flow-scripts at `indie_flow::orfs::ORFS_COMMIT` (sparse is fine:
//!       flow/{Makefile,scripts,util}, flow/platforms/{asap7,common}). On Windows check it out
//!       with `core.autocrlf=false` and real symlinks (or copy the two ASAP7 `*_211120.lib.gz`
//!       link targets over the links). It is mounted read-only at /pdk/orfs.
//!   INDIE_FLOW_TEST_DIR=F:\scratch          where to copy the design (default: the OS temp dir)
//!
//!   cargo test -p indie-cli --test flow_orfs_real -- --ignored --nocapture

use std::path::{Path, PathBuf};
use std::process::Command;

const BANNER: &str = "Predictive PDK, not manufacturable";

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), dest).unwrap();
        }
    }
}

fn indie(project: &Path, json: bool, args: &[&str]) -> (Option<i32>, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_indie"));
    cmd.env("MSYS_NO_PATHCONV", "1");
    if json {
        cmd.arg("--json");
    }
    let out = cmd
        .arg("-C")
        .arg(project)
        .arg("flow")
        .args(["--pdk-root", "/pdk"])
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn latest_record(project: &Path) -> serde_json::Value {
    let base = project.join("runs/flow");
    let name = std::fs::read_to_string(base.join("latest")).unwrap();
    let text = std::fs::read_to_string(base.join(name.trim()).join("run.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
#[ignore = "needs Docker, the engine image and an ORFS checkout; about ten minutes"]
fn aes_on_asap7_runs_end_to_end_and_reruns_from_a_step() {
    let orfs = std::env::var("INDIE_ORFS_DIR").expect("set INDIE_ORFS_DIR to an ORFS checkout");
    let base = std::env::var_os("INDIE_FLOW_TEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    std::fs::create_dir_all(&base).unwrap();
    let dir = tempfile::Builder::new()
        .prefix("indie-orfs-")
        .tempdir_in(base)
        .unwrap();
    let project = dir.path().join("aes");
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/golden/aes"),
        &project,
    );
    // The golden design is never edited: the mount of the ORFS checkout goes into the copy.
    let toml = project.join("indie.toml");
    let mut text = std::fs::read_to_string(&toml).unwrap();
    text.push_str(&format!(
        "\n[backends.docker]\nmounts = [{{ host = \"{}\", container = \"/pdk/orfs\", read_only = true }}]\n",
        orfs.replace('\\', "/")
    ));
    std::fs::write(&toml, text).unwrap();

    let started = std::time::Instant::now();
    let (code, stdout, stderr) = indie(&project, true, &[]);
    println!("full run: {:.0}s", started.elapsed().as_secs_f64());
    assert_eq!(
        code,
        Some(0),
        "{}\n{stderr}",
        stdout.lines().last().unwrap_or("")
    );
    let rec = latest_record(&project);
    println!("metrics: {}", rec["metrics"]);
    assert_eq!(rec["ok"], true, "{}", rec["summary"]);
    // CLAUDE.md rule 5: the banner is in run.json and in the JSON stream.
    assert!(rec["summary"].as_str().unwrap().contains(BANNER));
    assert!(stdout.contains(BANNER));
    let steps = rec["flow"]["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 6);
    assert!(
        steps
            .iter()
            .all(|s| s["state"] != "fail" && s["state"] != "skipped")
    );
    let m = &rec["metrics"];
    assert_eq!(m["drc_count"], 0, "router DRC clean");
    assert!(m["area_um2"].as_f64().unwrap() > 1000.0);
    assert!(m["wirelength_um"].as_f64().unwrap() > 10_000.0);
    let util = m["util_pct"].as_f64().unwrap();
    assert!(
        (30.0..50.0).contains(&util),
        "CORE_UTILIZATION = 40: {util}"
    );
    let wns = m["wns_ns"].as_f64().unwrap();
    assert!(wns.abs() < 1.0, "ps converted to ns: {wns}");
    let gds = rec["flow"]["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["kind"] == "gds" && Path::new(a["path"].as_str().unwrap()).is_file());
    assert!(gds, "6_final.gds exists on the host");

    // Rerun from a step reuses the earlier results and prints the banner in human output.
    let first_run = std::fs::read_to_string(project.join("runs/flow/latest")).unwrap();
    let (code, stdout, stderr) = indie(&project, false, &["--from", "route"]);
    assert_eq!(code, Some(0), "{stdout}\n{stderr}");
    assert!(stdout.contains(BANNER), "{stdout}");
    let rec = latest_record(&project);
    let states: Vec<_> = rec["flow"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["state"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(&states[..4], ["skipped"; 4]);
    assert!(
        states[4] != "skipped" && states[5] != "skipped",
        "{states:?}"
    );
    assert_ne!(
        std::fs::read_to_string(project.join("runs/flow/latest")).unwrap(),
        first_run
    );
}
