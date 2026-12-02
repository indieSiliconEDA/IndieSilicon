//! `indie flow` refuses Learning PDKs before it looks for any backend (CLAUDE.md rule 5), and its
//! JSON error never uses tapeout wording. No tools needed.

use std::process::Command;

fn project(pdk: &str, flow: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("rtl")).unwrap();
    std::fs::write(
        dir.path().join("rtl/top.v"),
        "module top(input clk); endmodule\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("indie.toml"),
        format!(
            "[project]\nname = \"p\"\ntop = \"top\"\n[pdk]\nname = \"{pdk}\"\n[constraints]\nclock_port = \"clk\"\nclock_period_ns = 10.0\n{flow}"
        ),
    )
    .unwrap();
    dir
}

fn run_flow(dir: &std::path::Path) -> (Option<i32>, serde_json::Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_indie"))
        .args(["--json", "-C"])
        .arg(dir)
        .arg("flow")
        .output()
        .unwrap();
    let v = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| {
        panic!("not JSON: {}", String::from_utf8_lossy(&out.stdout));
    });
    (out.status.code(), v)
}

#[test]
fn learning_pdk_goes_to_orfs_not_to_librelane() {
    // No backend with OpenROAD needs to exist: the engine is chosen first, and the error that
    // follows is about OpenROAD or the PDK, never about a missing ORFS flow or LibreLane.
    let dir = project("asap7", "");
    let (code, v) = run_flow(dir.path());
    assert_eq!(code, Some(2));
    let msg = v["error"].as_str().unwrap();
    assert!(
        !msg.contains("LibreLane") && !msg.contains("6B-orfs"),
        "{msg}"
    );
    let lower = msg.to_lowercase();
    assert!(
        !lower.contains("tapeout") && !lower.contains("manufacturing-ready"),
        "{msg}"
    );
}

#[test]
fn list_steps_for_a_learning_pdk_shows_the_orfs_targets() {
    let dir = project("asap7", "");
    let out = Command::new(env!("CARGO_BIN_EXE_indie"))
        .args(["--json", "-C"])
        .arg(dir.path())
        .args(["flow", "--list-steps"])
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["flow"], "orfs");
    let ids: Vec<_> = v["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        ["synth", "floorplan", "place", "cts", "route", "finish"]
    );
}

#[test]
fn forcing_librelane_on_a_learning_pdk_is_refused() {
    let dir = project("asap7", "[flow]\nengine = \"librelane\"\n");
    let (code, v) = run_flow(dir.path());
    assert_eq!(code, Some(2));
    let msg = v["error"].as_str().unwrap();
    assert!(
        msg.contains("learning PDK") && msg.contains("OpenROAD-flow-scripts"),
        "{msg}"
    );
    let lower = msg.to_lowercase();
    assert!(
        !lower.contains("tapeout") && !lower.contains("manufacturing-ready"),
        "{msg}"
    );
}

#[test]
fn a_project_without_a_pdk_says_what_to_add() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("indie.toml"),
        "[project]\nname = \"p\"\ntop = \"t\"\n",
    )
    .unwrap();
    let (code, v) = run_flow(dir.path());
    assert_eq!(code, Some(2));
    assert!(v["error"].as_str().unwrap().contains("[pdk]"), "{v}");
}
