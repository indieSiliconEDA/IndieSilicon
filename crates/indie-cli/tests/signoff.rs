//! `indie signoff` on the fixture runs of `indie-signoff` (real LibreLane report excerpts).

use std::path::Path;
use std::process::Command;

fn signoff(run: &str, pdk: &str) -> (Option<i32>, serde_json::Value) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../indie-signoff/tests/fixtures");
    let out = Command::new(env!("CARGO_BIN_EXE_indie"))
        .args(["--json", "signoff"])
        .arg(dir.join(run))
        .args(["--pdk", pdk])
        .output()
        .unwrap();
    let v = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)));
    (out.status.code(), v)
}

#[test]
fn a_clean_run_is_ready_on_a_fab_pdk_and_never_on_a_learning_pdk() {
    let (code, v) = signoff("librelane-clean", "sky130A");
    assert_eq!(code, Some(0), "{v}");
    assert_eq!(v["ready"], true);
    assert!(v["blockers"].as_array().unwrap().is_empty());
    assert!(v["notes"].to_string().contains("precheck"));
    assert!(v["checks"].as_array().unwrap().len() >= 9);

    let (code, v) = signoff("librelane-clean", "nangate45");
    assert_eq!(code, Some(1), "{v}");
    assert_eq!(v["ready"], false);
    assert!(
        v["blockers"][0]
            .as_str()
            .unwrap()
            .contains("cannot be manufactured")
    );
}

#[test]
fn a_failing_run_lists_every_blocker_and_exits_1() {
    let (code, v) = signoff("librelane-fail", "sky130A");
    assert_eq!(code, Some(1));
    let b = v["blockers"].to_string();
    for needle in [
        "LVS failed",
        "DRC (magic) failed",
        "antenna failed",
        "(nom_tt_025C_1v80) failed",
    ] {
        assert!(b.contains(needle), "{needle} in {b}");
    }
}

#[test]
fn a_missing_run_is_not_run_and_not_ready() {
    let (code, v) = signoff("does-not-exist", "sky130A");
    assert_eq!(code, Some(1));
    assert_eq!(v["ready"], false);
    assert!(
        v["checks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["status"] == "not_run")
    );
}

#[test]
fn human_output_has_a_table_and_a_verdict() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../indie-signoff/tests/fixtures/librelane-fail");
    let out = Command::new(env!("CARGO_BIN_EXE_indie"))
        .arg("signoff")
        .arg(dir)
        .args(["--pdk", "sky130A"])
        .output()
        .unwrap();
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(
        s.contains("NOT READY") && s.contains("FAIL") && s.contains("LVS"),
        "{s}"
    );
}

fn signoff_args(run: &str, pdk: &str, extra: &[&str]) -> (Option<i32>, serde_json::Value, String) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../indie-signoff/tests/fixtures");
    let out = Command::new(env!("CARGO_BIN_EXE_indie"))
        .args(["--json", "signoff"])
        .arg(dir.join(run))
        .args(["--pdk", pdk])
        .args(extra)
        .output()
        .unwrap();
    let v = serde_json::from_slice(&out.stdout).unwrap_or(serde_json::Value::Null);
    (
        out.status.code(),
        v,
        String::from_utf8_lossy(&out.stderr).into(),
    )
}

#[test]
fn require_clean_is_the_gate_for_a_learning_pdk() {
    let (code, v, _) = signoff_args("librelane-clean", "nangate45", &["--require", "clean"]);
    assert_eq!(code, Some(0), "{v}");
    assert_eq!(v["ready"], false);
    assert_eq!(v["gate"]["pass"], true);

    let (code, v, _) = signoff_args("librelane-clean", "nangate45", &["--require-ready"]);
    assert_eq!(code, Some(1));
    assert!(
        v["gate"]["message"]
            .as_str()
            .unwrap()
            .contains("--require clean"),
        "{v}"
    );

    let (code, ..) = signoff_args("librelane-fail", "nangate45", &["--require", "clean"]);
    assert_eq!(code, Some(1));
    let (code, ..) = signoff_args("librelane-clean", "sky130A", &["--require-ready"]);
    assert_eq!(code, Some(0));
    let (code, ..) = signoff_args("does-not-exist", "sky130A", &["--require", "clean"]);
    assert_eq!(code, Some(1));
}

#[test]
fn report_writes_a_self_contained_html_file() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("report.html");
    let (code, ..) = signoff_args(
        "librelane-fail",
        "asap7",
        &["--report", path.to_str().unwrap()],
    );
    assert_eq!(code, Some(1));
    let h = std::fs::read_to_string(&path).unwrap();
    assert!(h.contains("Predictive PDK, not manufacturable") && !h.contains("<script"));
    assert!(!h.to_lowercase().contains("manufacturing-ready"));
}

#[test]
fn a_run_that_recorded_no_steps_is_refused_with_a_clear_message() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp.path().join("run.json"),
        r#"{"op":"flow","ok":false,"flow":{"id":"librelane","steps":[]}}"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_indie"))
        .arg("signoff")
        .arg(tmp.path())
        .args(["--pdk", "sky130A"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(err.contains("recorded no flow steps"), "{err}");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("openroad-stapostpnr"));
}
