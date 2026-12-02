//! `indie layout`: surface tests that need no KLayout (real-KLayout CLI tests are `#[ignore]`).

use std::process::Command;

fn indie() -> Command {
    Command::new(env!("CARGO_BIN_EXE_indie"))
}

#[test]
fn layout_is_listed_in_help_with_its_subcommands() {
    let help = indie().arg("--help").output().unwrap();
    let help = String::from_utf8_lossy(&help.stdout);
    assert!(
        help.lines().any(|l| l.trim_start().starts_with("layout ")),
        "{help}"
    );
    let sub = indie().args(["layout", "--help"]).output().unwrap();
    let sub = String::from_utf8_lossy(&sub.stdout);
    for word in ["find", "open", "thumbnail"] {
        assert!(sub.contains(word), "{sub}");
    }
}

#[test]
fn a_bad_klayout_override_is_a_json_error_with_exit_2() {
    let out = indie()
        .env("INDIE_KLAYOUT", "/definitely/not/klayout")
        .args(["--json", "layout", "find"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["ok"], false);
    assert!(v["error"].as_str().unwrap().contains("INDIE_KLAYOUT"));
}

#[test]
fn bad_flag_values_fail_before_klayout_is_needed() {
    for args in [
        vec!["layout", "open", "x.gds", "--zoom", "1,2,3"],
        vec![
            "layout",
            "thumbnail",
            "x.gds",
            "-o",
            "o.png",
            "--size",
            "big",
        ],
    ] {
        let out = indie()
            .env("INDIE_KLAYOUT", "/definitely/not/klayout")
            .arg("--json")
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let msg = v["error"].as_str().unwrap();
        assert!(!msg.contains("INDIE_KLAYOUT"), "{args:?}: {msg}");
    }
}

#[test]
#[ignore = "needs KLayout"]
fn thumbnail_command_writes_a_png_and_json() {
    let dir = tempfile::tempdir().unwrap();
    let gds = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../indie-layout/tests/fixtures/tiny.gds");
    let out_png = dir.path().join("t.png");
    let out = indie()
        .args(["--json", "layout", "thumbnail"])
        .arg(&gds)
        .arg("-o")
        .arg(&out_png)
        .args(["--size", "200x100"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["top_cell"], "TOP");
    assert!(out_png.is_file());
}

#[test]
#[ignore = "needs KLayout"]
fn find_reports_the_installation() {
    let out = indie().args(["--json", "layout", "find"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["ok"], true);
    assert!(v["version"].as_str().unwrap().starts_with("0."));
}
