//! `indie tapeout`: the refusals and the absence of any override. No Docker, no network: every
//! case here is decided before a tool runs.

use std::path::Path;
use std::process::{Command, Output};

fn indie() -> Command {
    Command::new(env!("CARGO_BIN_EXE_indie"))
}

fn project(template: &str, pdk: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("p");
    let out = indie()
        .args(["new", "p", "--template", template])
        .current_dir(tmp.path())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let toml = std::fs::read_to_string(dir.join("indie.toml")).unwrap();
    let toml = toml.replace("name = \"sky130A\"", &format!("name = \"{pdk}\""));
    std::fs::write(dir.join("indie.toml"), toml).unwrap();
    tmp
}

fn tapeout(tmp: &tempfile::TempDir, args: &[&str]) -> Output {
    indie()
        .args(["--json", "-C"])
        .arg(tmp.path().join("p"))
        .arg("tapeout")
        .args(args)
        // Plausible override attempts through the environment change nothing.
        .env("INDIE_TAPEOUT_FORCE", "1")
        .env("INDIE_FORCE", "1")
        .env("FORCE", "1")
        .output()
        .unwrap()
}

fn last_json(out: &Output) -> serde_json::Value {
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text
        .lines()
        .rev()
        .find(|l| l.starts_with('{'))
        .unwrap_or_else(|| panic!("no JSON in {text}"));
    serde_json::from_str(line).unwrap()
}

#[test]
fn every_learning_pdk_is_refused_for_every_shuttle_and_nothing_is_written() {
    let learning = ["asap7", "nangate45", "gt2n", "osu025"];
    for pdk in learning {
        let tmp = project("tt_sky130", pdk);
        for shuttle in ["tinytapeout", "waferspace-gf180", "ihp"] {
            for extra in [&[][..], &["--package-only"][..]] {
                let mut args = vec![shuttle];
                args.extend(extra);
                let out = tapeout(&tmp, &args);
                assert_eq!(out.status.code(), Some(1), "{pdk} {shuttle} {extra:?}");
                let v = last_json(&out);
                assert_eq!(v["event"], "tapeout_refused");
                assert_eq!(v["stage"], "PDK");
                assert!(
                    v["reasons"][0]
                        .as_str()
                        .unwrap()
                        .contains("cannot be manufactured"),
                    "{v}"
                );
            }
        }
        assert!(
            !tmp.path().join("p/runs/tapeout").exists(),
            "no package for {pdk}"
        );
        assert!(
            !tmp.path().join("p/.indie").exists(),
            "nothing fetched for {pdk}"
        );
    }
}

#[test]
fn a_run_without_signoff_reports_is_refused_even_with_package_only() {
    let tmp = project("tt_sky130", "sky130A");
    let empty = tmp.path().join("run");
    std::fs::create_dir_all(&empty).unwrap();
    let out = tapeout(
        &tmp,
        &[
            "tinytapeout",
            "--package-only",
            "--run",
            empty.to_str().unwrap(),
        ],
    );
    assert_eq!(out.status.code(), Some(1));
    let v = last_json(&out);
    assert_eq!(v["event"], "tapeout_refused");
    assert_eq!(v["stage"], "signoff");
    assert!(
        v["reasons"].as_array().unwrap().len() >= 5,
        "every blocker listed: {v}"
    );
}

#[test]
fn a_shuttle_that_does_not_take_the_pdk_is_refused() {
    let tmp = project("tt_sky130", "sky130A");
    let out = tapeout(&tmp, &["waferspace-gf180", "--package-only"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        last_json(&out)["reasons"][0]
            .as_str()
            .unwrap()
            .contains("does not take")
    );
}

#[test]
fn the_options_are_exactly_these_and_none_is_an_override() {
    let out = indie().args(["tapeout", "--help"]).output().unwrap();
    let help = String::from_utf8_lossy(&out.stdout).to_string();
    let mut flags: Vec<String> = help
        .lines()
        .filter(|l| l.trim_start().starts_with('-') || l.trim_start().starts_with("--"))
        .filter_map(|l| {
            l.split_whitespace()
                .find(|w| w.starts_with("--"))
                .map(|w| w.trim_end_matches(',').to_string())
        })
        .collect();
    flags.sort();
    let expected = [
        "--apply",
        "--checklist",
        "--dir",
        "--help",
        "--info-feed",
        "--json",
        "--list",
        "--out",
        "--package-only",
        "--pdk-root",
        "--prepare",
        "--quiet",
        "--remote",
        "--run",
        "--slot",
        "--verbose",
    ];
    assert_eq!(
        flags, expected,
        "a new option must be reviewed against rule 5: {help}"
    );
    let lower = help.to_lowercase();
    for word in ["force", "override", "--yes", "ignore", "--skip", "unsafe"] {
        assert!(!lower.contains(word), "help mentions {word}");
    }
    // The gate's source has no switch either.
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/cmd/tapeout.rs");
    let text = std::fs::read_to_string(src).unwrap();
    assert!(!text.contains("env::var"));
}

#[test]
fn list_and_checklist_work_without_a_project() {
    let tmp = tempfile::tempdir().unwrap();
    let out = indie()
        .args(["--json", "-C"])
        .arg(tmp.path())
        .args(["tapeout", "--list"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        v["info"]["feed"]["last_updated"].as_str().unwrap().len(),
        10
    );
    assert_eq!(v["shuttles"].as_array().unwrap().len(), 3);
    let out = indie()
        .args(["-C"])
        .arg(tmp.path())
        .args(["tapeout", "ihp", "--checklist"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("Nothing has been submitted"));
}

#[test]
fn a_learning_pdk_sees_the_refusal_and_no_shuttle_ui() {
    let tmp = project("tt_sky130", "asap7");
    let out = indie()
        .args(["-C"])
        .arg(tmp.path().join("p"))
        .args([
            "tapeout",
            "tinytapeout",
            "--info-feed",
            "https://example.invalid/feed.json",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8_lossy(&out.stdout).to_lowercase();
    assert!(text.contains("refused"), "{text}");
    for word in [
        "deadline",
        "price",
        "last updated",
        "submit",
        "package:",
        "checklist",
    ] {
        assert!(
            !text.contains(word),
            "a Learning PDK must not see {word:?}: {text}"
        );
    }
    assert!(
        String::from_utf8_lossy(&out.stderr).is_empty(),
        "the feed is not even contacted"
    );
}
