//! `indie info` on a fresh template project (no EDA tools needed: it only reads files).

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
fn info_json_on_a_fresh_project_has_nulls_for_everything_not_run() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(indie(tmp.path(), &["new", "chip"]).status.success());
    let root = tmp.path().join("chip");

    let out = indie(&root, &["info", "--json"]);
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["name"], "chip");
    assert!(v["top"].is_string());
    assert!(v["language"].is_string());
    for k in ["last_run", "synth", "sta", "learning_note"] {
        assert!(v[k].is_null(), "{k}: {v}");
    }

    let human = indie(&root, &["info"]);
    let text = String::from_utf8_lossy(&human.stdout);
    assert!(text.starts_with("project"), "{text}");
    assert!(text.contains("last run  -"), "{text}");
}
