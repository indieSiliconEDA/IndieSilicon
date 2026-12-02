//! `indie flow vars`: lists the real LibreLane metadata, checks and edits `[flow.config]`
//! without losing comments. No tools needed.

use std::process::Command;

const TOML: &str = "[project]\nname = \"p\"\ntop = \"top\"\n[pdk]\nname = \"sky130A\"\n[constraints]\nclock_port = \"clk\"\nclock_period_ns = 10.0\n\n[flow.config]\n# how full the core is\nFP_CORE_UTIL = 40 # percent\n";

fn indie(dir: &std::path::Path, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_indie"))
        .args(["--json", "-C"])
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    (out.status.code(), String::from_utf8(out.stdout).unwrap())
}

#[test]
fn lists_edits_and_checks_the_config() {
    let dir = tempfile::tempdir().unwrap();
    let toml = dir.path().join("indie.toml");
    std::fs::write(&toml, TOML).unwrap();

    let (code, out) = indie(dir.path(), &["flow", "vars", "--filter", "density"]);
    assert_eq!(code, Some(0));
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["librelane"], "3.1.0.dev6");
    assert!(
        v["variables"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["name"] == "PL_TARGET_DENSITY_PCT")
    );

    let (code, out) = indie(
        dir.path(),
        &[
            "flow",
            "vars",
            "--set",
            "PL_TARGET_DENSITY_PCT=60",
            "--unset",
            "NOPE",
        ],
    );
    assert_eq!(code, Some(0), "{out}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["invalidation"]["from"], "OpenROAD.GlobalPlacementSkipIO");
    let text = std::fs::read_to_string(&toml).unwrap();
    assert!(text.contains("# how full the core is\nFP_CORE_UTIL = 40 # percent\n"));
    assert!(text.contains("PL_TARGET_DENSITY_PCT = 60"));

    // A value of the wrong type is refused and the file stays as it was.
    let (code, out) = indie(
        dir.path(),
        &["flow", "vars", "--set", "FP_CORE_UTIL=\"lots\""],
    );
    assert_eq!(code, Some(1), "{out}");
    assert_eq!(std::fs::read_to_string(&toml).unwrap(), text);

    let (code, out) = indie(dir.path(), &["flow", "vars", "--check"]);
    assert_eq!(code, Some(0));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&out).unwrap()["ok"],
        true
    );
}

#[test]
fn orfs_list_says_it_is_not_verified() {
    let dir = tempfile::tempdir().unwrap();
    let (code, out) = indie(dir.path(), &["flow", "vars", "--engine", "orfs"]);
    assert_eq!(code, Some(0));
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["verified"], false);
    assert!(
        v["note"]
            .as_str()
            .unwrap()
            .contains("not verified against a run")
    );
}
