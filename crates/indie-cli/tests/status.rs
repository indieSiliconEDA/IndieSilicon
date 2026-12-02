//! `indie status` on a fresh template project (no EDA tools needed: it only reads `runs/`).

use std::path::Path;
use std::process::{Command, Output};

fn indie(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_indie"))
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn status_json_on_a_fresh_project_has_five_stages_and_nothing_run() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(indie(tmp.path(), &["new", "chip"]).status.success());
    let root = tmp.path().join("chip");

    let out = indie(&root, &["status", "--json"]);
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let stages: Vec<(&str, &str)> = v["stages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["stage"].as_str().unwrap(), s["state"].as_str().unwrap()))
        .collect();
    assert_eq!(
        stages,
        [
            ("design", "not_run"), // sources exist, but no lint has run
            ("verify", "not_run"),
            ("synthesize", "not_run"),
            ("implement", "not_run"),
            ("analyze", "not_run"),
        ]
    );
    assert!(v["pdk_class"].is_null());
    assert!(v["learning_note"].is_null());

    let human = indie(&root, &["status"]);
    let text = String::from_utf8_lossy(&human.stdout);
    assert_eq!(text.lines().count(), 5, "{text}");
    assert!(text.lines().next().unwrap().starts_with("design"), "{text}");
    assert!(text.contains("not run"));
}
