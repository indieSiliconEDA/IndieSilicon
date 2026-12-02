//! CLI surface tests: exit codes, hidden stubs, `new` + `templates`. No EDA tools needed.

use std::process::Command;

fn indie() -> Command {
    Command::new(env!("CARGO_BIN_EXE_indie"))
}

/// Commands created as hidden stubs by W0-contracts, with their owning task. When a task
/// implements its command, it removes the entry here.
const STUBS: &[(&str, &str)] = &[];

#[test]
fn stubs_are_hidden_and_exit_2_naming_their_task() {
    let help = indie().arg("--help").output().unwrap();
    let help = String::from_utf8_lossy(&help.stdout);
    for (cmd, task) in STUBS {
        assert!(
            !help
                .lines()
                .any(|l| l.trim_start().starts_with(&format!("{cmd} "))),
            "`{cmd}` is still a stub and should be hidden from --help"
        );
        let out = indie().args(["--json", cmd]).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{cmd}");
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["ok"], false);
        assert!(
            v["error"].as_str().unwrap().contains(task),
            "{cmd} should name {task}"
        );
    }
}

#[test]
fn new_creates_a_project_and_templates_lists_it() {
    let tmp = tempfile::tempdir().unwrap();
    let out = indie()
        .args(["--json", "-C"])
        .arg(tmp.path())
        .args(["new", "chip"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(tmp.path().join("chip/indie.toml").is_file());

    let out = indie().args(["--json", "templates"]).output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v.as_array().unwrap().iter().any(|t| t["name"] == "counter"));
}

#[test]
fn operations_outside_a_project_fail_with_exit_2() {
    let tmp = tempfile::tempdir().unwrap();
    let out = indie()
        .args(["--json", "-C"])
        .arg(tmp.path())
        .arg("sim")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v["error"].as_str().unwrap().contains("indie.toml"));
}

#[test]
fn schematic_is_listed_and_needs_a_project() {
    let help = indie().arg("--help").output().unwrap();
    let help = String::from_utf8_lossy(&help.stdout);
    assert!(
        help.lines()
            .any(|l| l.trim_start().starts_with("schematic ")),
        "{help}"
    );
    let tmp = tempfile::tempdir().unwrap();
    let out = indie()
        .args(["--json", "-C"])
        .arg(tmp.path())
        .arg("schematic")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v["error"].as_str().unwrap().contains("indie.toml"));
}

#[test]
fn pdk_list_and_info_work_without_a_linux_backend() {
    let out = indie()
        .args(["--json", "pdk", "list", "--offline"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let pdks = v["pdks"].as_array().unwrap();
    assert_eq!(pdks.len(), 8);
    for p in pdks {
        let learning = p["class_label"] == "Learning";
        // CLAUDE.md rule 5: Learning PDKs are never manufacturable and carry the banner.
        assert_eq!(p["manufacturable"], !learning, "{p}");
        assert_eq!(
            p["banner"] == "Predictive PDK, not manufacturable",
            learning,
            "{p}"
        );
        assert!(p["installed"].is_null());
    }

    let out = indie()
        .args(["pdk", "info", "icsprout55", "--offline"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("strictly prohibited"), "{text}");
    assert!(text.contains("Fab (experimental)"), "{text}");

    let out = indie()
        .args(["pdk", "info", "gt2n", "--offline"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_lowercase();
    assert!(
        text.contains("predictive pdk, not manufacturable"),
        "{text}"
    );
    assert!(!text.contains("tapeout") && !text.contains("manufacturing-ready"));

    let out = indie()
        .args(["--json", "pdk", "info", "nope", "--offline"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v["error"].as_str().unwrap().contains("unknown PDK"));
}

#[test]
fn ci_annotate_prints_workflow_commands_and_appends_a_summary() {
    let dir = tempfile::tempdir().unwrap();
    let rec = dir.path().join("01-lint.json");
    std::fs::write(
        &rec,
        serde_json::json!({
            "op": "lint", "ok": false, "summary": "1 error", "duration_ms": 20,
            "diagnostics": [{
                "severity": "error", "tool": "iverilog", "message": "syntax error, bad: 100%",
                "file": dir.path().join("rtl").join("a.v"), "line": 4
            }]
        })
        .to_string(),
    )
    .unwrap();
    let summary = dir.path().join("summary.md");
    let out = indie()
        .args(["ci", "annotate", "--root"])
        .arg(dir.path())
        .arg("--summary")
        .arg(&summary)
        .arg(&rec)
        .output()
        .unwrap();
    // Exit 0 even though the run failed: the action decides from the command exit codes.
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "::error file=rtl/a.v,line=4,title=indie lint (iverilog)::syntax error, bad: 100%25"
    );
    let md = std::fs::read_to_string(&summary).unwrap();
    assert!(md.contains("| `lint` | FAIL | 1 | 0 |"), "{md}");

    // A second call appends (GITHUB_STEP_SUMMARY is shared by all steps).
    indie()
        .args(["ci", "annotate", "--summary"])
        .arg(&summary)
        .arg(&rec)
        .output()
        .unwrap();
    let md = std::fs::read_to_string(&summary).unwrap();
    assert_eq!(md.matches("### indie").count(), 2);

    // Unreadable input: error annotation, exit 1.
    let out = indie()
        .args(["ci", "annotate"])
        .arg(dir.path().join("missing.json"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("::error title=indie ci::"));

    // --json prints a result object instead of workflow commands.
    let out = indie()
        .args(["--json", "ci", "annotate"])
        .arg(&rec)
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["annotations"], 1);
}
