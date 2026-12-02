//! `indie wave` against the small counter fixtures in indie-wave. No EDA tools needed.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn indie() -> Command {
    Command::new(env!("CARGO_BIN_EXE_indie"))
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../indie-wave/tests/fixtures")
        .join(name)
}

fn text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn list_and_filter_in_json_and_text() {
    for file in ["counter.vcd", "counter.fst"] {
        let out = indie()
            .args(["--json", "wave"])
            .arg(fixture(file))
            .args(["--list", "dut."])
            .output()
            .unwrap();
        assert!(out.status.success(), "{file}");
        let v: serde_json::Value = serde_json::from_str(&text(&out)).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["info"]["timescale"], "1ps");
        let names: Vec<_> = v["signals"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"tb_counter.dut.count"), "{names:?}");
        assert!(names.iter().all(|n| n.contains("dut.")));
    }
    let out = indie()
        .arg("wave")
        .arg(fixture("counter.vcd"))
        .arg("--list")
        .output()
        .unwrap();
    let t = text(&out);
    assert!(
        t.contains("tb_counter.count") && t.contains("8[7:0]"),
        "{t}"
    );
}

#[test]
fn windowed_query_json_and_table() {
    let out = indie()
        .args(["--json", "wave"])
        .arg(fixture("counter.fst"))
        .args(["-s", "tb_counter.count", "-s", "tb_counter.en"])
        .args(["--from", "0", "--to", "50ns"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_str(&text(&out)).unwrap();
    assert_eq!(v["window"]["to_fs"], 50_000_000u64);
    let count = &v["signals"][0];
    assert_eq!(count["name"], "tb_counter.count");
    assert_eq!(count["total_changes"], 6);
    assert_eq!(count["changes"][1]["time"], "5ns");
    assert_eq!(count["changes"][1]["value"], "0x00");

    let out = indie()
        .arg("wave")
        .arg(fixture("counter.vcd"))
        .args(["-s", "tb_counter.count", "--to", "50ns", "--radix", "dec"])
        .output()
        .unwrap();
    let t = text(&out);
    assert!(
        t.lines()
            .any(|l| l.starts_with("25ns") && l.contains("  2")),
        "{t}"
    );
}

#[test]
fn default_target_is_the_latest_sim_run() {
    let tmp = tempfile::tempdir().unwrap();
    let proj = tmp.path().join("p");
    assert!(
        indie()
            .arg("new")
            .arg(&proj)
            .output()
            .unwrap()
            .status
            .success()
    );

    // No run yet: a clear error, exit 2.
    let out = indie()
        .args(["--json", "-C"])
        .arg(&proj)
        .args(["wave", "--list"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(text(&out).contains("no `sim` run yet"), "{}", text(&out));

    let run = proj.join("runs/sim/20260101-000000");
    std::fs::create_dir_all(&run).unwrap();
    std::fs::copy(fixture("counter.vcd"), run.join("waves.vcd")).unwrap();
    std::fs::write(proj.join("runs/sim/latest"), "20260101-000000").unwrap();

    let out = indie()
        .args(["--json", "-C"])
        .arg(&proj)
        .args(["wave", "-s", "tb_counter.en", "--from", "0", "--to", "10ns"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_str(&text(&out)).unwrap();
    assert_eq!(v["signals"][0]["changes"].as_array().unwrap().len(), 2);

    // The op name and the run directory work as targets too.
    for target in ["sim", "runs/sim/20260101-000000"] {
        let out = indie()
            .args(["-C"])
            .arg(&proj)
            .args(["wave", target, "--list", "clk"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{target}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn errors_are_clear() {
    let out = indie()
        .args(["--json", "wave"])
        .arg(fixture("counter.vcd"))
        .args(["-s", "tb_counter.cnt"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let v: serde_json::Value = serde_json::from_str(&text(&out)).unwrap();
    assert_eq!(v["ok"], false);
    assert!(v["error"].as_str().unwrap().contains("no signal named"));

    let out = indie()
        .args(["wave"])
        .arg(fixture("counter.vcd"))
        .args(["-s", "tb_counter.en", "--from", "50ns", "--to", "10ns"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let out = indie().args(["wave", "no-such-file.vcd"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}
