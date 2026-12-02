//! `indie ask --dry-run` and `indie auth status`: offline, never touch the keychain or network.

use std::path::Path;
use std::process::{Command, Output};

fn indie(dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_indie"));
    c.arg("-C").arg(dir).env_remove("INDIE_MODEL");
    c
}

fn counter(tmp: &Path) -> std::path::PathBuf {
    let out = Command::new(env!("CARGO_BIN_EXE_indie"))
        .args(["-C"])
        .arg(tmp)
        .args(["new", "chip"])
        .output()
        .unwrap();
    assert!(out.status.success());
    tmp.join("chip")
}

fn stdout_json(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)))
}

#[test]
fn dry_run_prints_a_valid_request_with_no_key_and_sends_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let proj = counter(tmp.path());
    let out = indie(&proj)
        .args(["--json", "ask", "--dry-run", "why does sim fail?"])
        .env_remove("ANTHROPIC_API_KEY")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = stdout_json(&out);
    assert_eq!(v["dry_run"], true);
    let req = &v["request"];
    assert_eq!(req["method"], "POST");
    assert_eq!(req["url"], "https://api.anthropic.com/v1/messages");
    assert_eq!(req["headers"]["x-api-key"], "<redacted>");
    let body = &req["body"];
    assert_eq!(body["model"], "claude-sonnet-5-5");
    assert_eq!(body["stream"], true);
    assert!(body["max_tokens"].as_u64().unwrap() >= 1024);
    assert!(
        body["system"][0]["text"]
            .as_str()
            .unwrap()
            .contains("IndieSilicon")
    );
    assert!(!body["tools"].as_array().unwrap().is_empty());
    let last = body["messages"][0]["content"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(last["text"], "why does sim fail?");
}

#[test]
fn dry_run_never_shows_the_key_and_honours_model_precedence() {
    let tmp = tempfile::tempdir().unwrap();
    let proj = counter(tmp.path());
    let toml = std::fs::read_to_string(proj.join("indie.toml")).unwrap();
    std::fs::write(
        proj.join("indie.toml"),
        format!("{toml}\n[agent]\nmodel = \"claude-opus-5-5\"\nmax_output_tokens = 2048\n"),
    )
    .unwrap();

    let ask = |model_env: Option<&str>, flag: Option<&str>| {
        let mut c = indie(&proj);
        c.args(["--json", "ask", "--dry-run"]);
        if let Some(f) = flag {
            c.args(["--model", f]);
        }
        c.arg("hello").env("ANTHROPIC_API_KEY", "sk-ant-TOPSECRET");
        if let Some(m) = model_env {
            c.env("INDIE_MODEL", m);
        }
        let out = c.output().unwrap();
        assert!(out.status.success());
        assert!(!String::from_utf8_lossy(&out.stdout).contains("TOPSECRET"));
        assert!(!String::from_utf8_lossy(&out.stderr).contains("TOPSECRET"));
        stdout_json(&out)["request"]["body"].clone()
    };
    let b = ask(None, None);
    assert_eq!(b["model"], "claude-opus-5-5");
    assert_eq!(b["max_tokens"], 2048);
    assert_eq!(
        ask(Some("claude-haiku-5-5"), None)["model"],
        "claude-haiku-5-5"
    );
    assert_eq!(
        ask(Some("claude-haiku-5-5"), Some("claude-opus-5"))["model"],
        "claude-opus-5"
    );
}

#[test]
fn dry_run_outside_a_project_fails_with_exit_2() {
    let tmp = tempfile::tempdir().unwrap();
    let out = indie(tmp.path())
        .args(["--json", "ask", "--dry-run", "hi"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn auth_status_reports_the_environment_without_leaking_it() {
    let tmp = tempfile::tempdir().unwrap();
    let out = indie(tmp.path())
        .args(["--json", "auth", "status"])
        .env("ANTHROPIC_API_KEY", "sk-ant-TOPSECRET")
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(!text.contains("TOPSECRET"));
    let v = stdout_json(&out);
    assert_eq!(v["configured"], true);
    assert_eq!(v["source"], "environment");
}

#[test]
fn ask_and_auth_are_listed_in_help() {
    let out = Command::new(env!("CARGO_BIN_EXE_indie"))
        .arg("--help")
        .output()
        .unwrap();
    let help = String::from_utf8_lossy(&out.stdout).to_string();
    for cmd in ["ask", "auth"] {
        assert!(
            help.lines()
                .any(|l| l.trim_start().starts_with(&format!("{cmd} "))),
            "{cmd} should be visible"
        );
    }
    // And there is no way to skip the approval prompt.
    let out = Command::new(env!("CARGO_BIN_EXE_indie"))
        .args(["ask", "--help"])
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&out.stdout).contains("--yes"));
}
