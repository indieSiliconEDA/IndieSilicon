//! `indie hierarchy`. The first test needs no tools; the others call real slang
//! (`cargo test -p indie-cli --test hierarchy -- --ignored`, with `INDIE_OSS_CAD_SUITE` set).

use std::path::Path;
use std::process::{Command, Output};

fn indie() -> Command {
    Command::new(env!("CARGO_BIN_EXE_indie"))
}

fn text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn three_level(dir: &Path) {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../indie-core/tests/fixtures/hier/rtl");
    std::fs::create_dir_all(dir.join("rtl")).unwrap();
    for f in ["leaf.v", "mid.v", "top.v"] {
        std::fs::copy(src.join(f), dir.join("rtl").join(f)).unwrap();
    }
    std::fs::write(
        dir.join("indie.toml"),
        "[project]\nname = \"h3\"\ntop = \"top\"\n\n[sources]\nrtl = [\"rtl/*.v\"]\n",
    )
    .unwrap();
}

#[test]
fn it_is_a_visible_command_that_fails_cleanly_without_slang() {
    let help = indie().arg("--help").output().unwrap();
    assert!(
        text(&help)
            .lines()
            .any(|l| l.trim_start().starts_with("hierarchy "))
    );
    let tmp = tempfile::tempdir().unwrap();
    three_level(tmp.path());
    let out = indie()
        .args(["--json", "-C"])
        .arg(tmp.path())
        .arg("hierarchy")
        .env("INDIE_TOOL_PATH", tmp.path())
        .env("INDIE_TOOLS_DIR", tmp.path())
        .env_remove("INDIE_OSS_CAD_SUITE")
        .env("PATH", "")
        .output()
        .unwrap();
    // Exit 2 = the command could not run (a missing tool), not "ran and found nothing".
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    let v: serde_json::Value = serde_json::from_str(&text(&out)).unwrap();
    assert_eq!(v["ok"], false);
    assert!(v["error"].as_str().unwrap().contains("slang"), "{v}");
}

#[test]
#[ignore = "needs slang"]
fn build_find_drivers_loads_and_decl_in_json() {
    let tmp = tempfile::tempdir().unwrap();
    three_level(tmp.path());
    let run = |args: &[&str]| {
        let out = indie()
            .args(["--json", "-C"])
            .arg(tmp.path())
            .args(args)
            .output()
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(&text(&out))
            .unwrap_or_else(|e| panic!("{args:?}: {e}: {}", text(&out)));
        (out.status.success(), v)
    };

    let (ok, v) = run(&["hierarchy"]);
    assert!(ok, "{v}");
    assert_eq!(v["instances"].as_array().unwrap().len(), 4);
    assert_eq!(v["modules"]["leaf"], 2);

    let (ok, v) = run(&[
        "hierarchy",
        "find",
        "q",
        "--file",
        "rtl/leaf.v",
        "--line",
        "10",
    ]);
    assert!(ok, "{v}");
    let paths: Vec<_> = v["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["top.u_mid.u_a.q", "top.u_mid.u_b.q"]);

    let (ok, v) = run(&["hierarchy", "drivers", "top.u_mid.a"]);
    assert!(ok, "{v}");
    assert_eq!(v["drivers"][0]["via"], "top.u_mid.u_a.q");

    // A path rooted at a testbench still resolves.
    let (ok, v) = run(&["hierarchy", "loads", "tb.dut.u_mid.a"]);
    assert!(ok, "{v}");
    assert_eq!(v["loads"][0]["text"], "assign sum = a ^ b;");

    let (ok, v) = run(&["hierarchy", "decl", "top.u_mid.u_b.q"]);
    assert!(ok, "{v}");
    assert_eq!(v["hits"][0]["decl"]["file"], "rtl/leaf.v");
    assert_eq!(v["hits"][0]["decl"]["line"], 4);

    let (ok, v) = run(&["hierarchy", "decl", "top.nope"]);
    assert!(!ok);
    assert_eq!(v["ok"], false);
}
