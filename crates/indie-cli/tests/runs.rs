//! `indie runs`: list, diff and prune on fabricated run directories (no EDA tools needed).

use std::path::Path;
use std::process::{Command, Output};

fn indie(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_indie"))
        .args(["--json", "-C"])
        .arg(dir)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

fn json(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)))
}

fn project() -> (tempfile::TempDir, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    assert!(indie(tmp.path(), &["new", "chip"]).status.success());
    let root = tmp.path().join("chip");
    let runs = root.join("runs");
    let put = |op: &str, name: &str, ok: bool, ms: u64, verdict: &str| {
        let d = runs.join(op).join(name);
        std::fs::create_dir_all(&d).unwrap();
        let rec = serde_json::json!({
            "op": op, "ok": ok, "summary": verdict, "run_dir": "x",
            "started": "2026-11-01T09:00:00+00:00", "duration_ms": ms,
            "commands": [], "diagnostics": [], "artifacts": [],
            "metrics": {"verdict": verdict}, "future_key": 1
        });
        std::fs::write(d.join("run.json"), rec.to_string()).unwrap();
    };
    put("sim", "20261101-090000", false, 900, "fail");
    put("sim", "20261102-090000", true, 400, "pass");
    // A run killed mid-write and a directory with no record at all.
    let d = runs.join("sim").join("20261103-090000");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("run.json"), "{\"ok\": tr").unwrap();
    std::fs::create_dir_all(runs.join("sim").join("20200101-000000")).unwrap();
    (tmp, root)
}

#[test]
fn lists_every_run_including_broken_ones_and_filters() {
    let (_tmp, root) = project();
    let v = json(&indie(&root, &["runs"]));
    let runs = v["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 4);
    let status = |id: &str| {
        runs.iter()
            .find(|r| r["name"] == id)
            .map(|r| r["status"].as_str().unwrap().to_string())
    };
    assert_eq!(status("20261103-090000").as_deref(), Some("corrupt"));
    assert_eq!(status("20200101-000000").as_deref(), Some("incomplete"));
    assert_eq!(status("20261102-090000").as_deref(), Some("ok"));
    // The newest run has the highest number (the oldest is 1), also when `--limit` hides the rest.
    assert_eq!(runs[0]["number"], 4);
    let newest = json(&indie(&root, &["runs", "--limit", "1"]));
    assert_eq!(newest["runs"][0]["number"], 4);

    let v = json(&indie(&root, &["runs", "sim", "--status", "failed"]));
    assert_eq!(v["runs"].as_array().unwrap().len(), 1);
    let v = json(&indie(&root, &["runs", "--limit", "2"]));
    assert_eq!(v["runs"].as_array().unwrap().len(), 2);
    assert_eq!(v["total"], 4);
    assert_eq!(
        json(&indie(&root, &["runs", "synth"]))["runs"],
        serde_json::json!([])
    );
}

#[test]
fn diff_shows_duration_and_verdict_changes() {
    let (_tmp, root) = project();
    let out = indie(&root, &["runs", "diff", "sim/20261101", "sim/20261102"]);
    assert!(out.status.success());
    let d = &json(&out)["diff"];
    assert_eq!(d["status_changed"], true);
    let m = |k: &str| {
        d["metrics"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["key"] == k)
            .unwrap()
            .clone()
    };
    assert_eq!(m("duration_ms")["judgement"], "improved");
    assert_eq!(m("duration_ms")["delta"], -500.0);
    assert_eq!(m("verdict")["a"], "fail");
    assert_eq!(m("verdict")["b"], "pass");
    let bad = indie(&root, &["runs", "diff", "sim/latest", "sim/nope"]);
    assert_eq!(bad.status.code(), Some(2));
}

#[test]
fn a_big_config_diff_is_capped_unless_full() {
    let (_tmp, root) = project();
    for (name, tag) in [("20261101-090000", "old"), ("20261102-090000", "new")] {
        let d = root.join("runs/sim").join(name);
        for f in 0..12 {
            let text: String = (0..30).map(|i| format!("v{i} = \"{tag}\"\n")).collect();
            std::fs::write(d.join(format!("c{f:02}.toml")), text).unwrap();
        }
    }
    let human = |extra: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_indie"))
            .arg("-C")
            .arg(&root)
            .args(["runs", "diff", "sim/20261101", "sim/20261102"])
            .args(extra)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    };
    let short = human(&[]);
    assert!(short.lines().count() < 100, "{short}");
    assert!(short.contains("12 files"), "{short}");
    assert!(
        short.contains("more files, use --json or --full"),
        "{short}"
    );
    assert!(
        short.contains("more lines, use --json or --full"),
        "{short}"
    );
    let full = human(&["--full"]);
    assert!(full.lines().count() > 12 * 30, "{}", full.lines().count());
    assert!(!full.contains("use --json or --full"), "{full}");
    // --json is unchanged: every file with its lines.
    let v = json(&indie(
        &root,
        &["runs", "diff", "sim/20261101", "sim/20261102"],
    ));
    assert_eq!(v["diff"]["configs"].as_array().unwrap().len(), 12);
}

#[test]
fn prune_previews_asks_for_yes_and_only_deletes_run_dirs() {
    let (_tmp, root) = project();
    std::fs::write(root.join("keep.txt"), "x").unwrap();

    let dry = json(&indie(
        &root,
        &["runs", "prune", "--keep", "1", "--dry-run"],
    ));
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["plan"]["delete"].as_array().unwrap().len(), 3);
    assert!(root.join("runs/sim/20261101-090000").is_dir());

    // No terminal and no --yes: refuses, deletes nothing.
    let refused = indie(&root, &["runs", "prune", "--keep", "1"]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(root.join("runs/sim/20261101-090000").is_dir());

    let done = json(&indie(&root, &["runs", "prune", "--keep", "1", "--yes"]));
    assert_eq!(done["deleted"].as_array().unwrap().len(), 3);
    assert!(!root.join("runs/sim/20261101-090000").exists());
    assert!(root.join("runs/sim/20261103-090000").is_dir());
    assert!(root.join("keep.txt").is_file());
    assert!(root.join("indie.toml").is_file());
}
