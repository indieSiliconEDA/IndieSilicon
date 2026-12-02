//! `indie lsp --print-config` and `indie fmt` argument handling. No EDA tools needed.

use std::process::Command;

fn indie() -> Command {
    Command::new(env!("CARGO_BIN_EXE_indie"))
}

fn project() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let out = indie()
        .args(["new", "chip", "--template", "counter"])
        .current_dir(d.path())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    d
}

#[test]
fn lsp_print_config_generates_the_slang_file_list() {
    let d = project();
    let out = indie()
        .args(["--json", "lsp", "--print-config"])
        .current_dir(d.path().join("chip"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["ok"], true);
    let list = v["file_list"].as_str().unwrap();
    assert!(list.contains("--top counter"), "{list}");
    assert!(
        list.contains("rtl/counter.v") && list.contains("tb/tb_counter.v"),
        "{list}"
    );
    assert_eq!(v["server_json"]["flags"], "-f .slang/local/indie.f");
    // Printing must not write into the project.
    assert!(!d.path().join("chip/.slang").exists());
}

#[test]
fn fmt_and_lsp_are_listed_and_fmt_rejects_missing_files() {
    let help = String::from_utf8(indie().arg("--help").output().unwrap().stdout).unwrap();
    for cmd in ["lsp", "fmt"] {
        assert!(
            help.lines()
                .any(|l| l.trim_start().starts_with(&format!("{cmd} "))),
            "{cmd} should be in --help"
        );
    }
    let d = project();
    let out = indie()
        .args(["--json", "fmt", "no/such/file.sv"])
        .current_dir(d.path().join("chip"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stdout).contains("no such file"));
}
