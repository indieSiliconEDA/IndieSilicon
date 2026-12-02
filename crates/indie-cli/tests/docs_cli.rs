//! The committed CLI reference (`site/src/reference/cli.md`) must equal what
//! `indie docs cli --markdown` prints. Regenerate it with:
//! `cargo run -p indie-cli -- docs cli --markdown > site/src/reference/cli.md`

use std::path::Path;
use std::process::Command;

#[test]
fn committed_cli_reference_matches_the_generator() {
    let out = Command::new(env!("CARGO_BIN_EXE_indie"))
        .args(["docs", "cli", "--markdown"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let generated = String::from_utf8(out.stdout).unwrap();
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site/src/reference/cli.md");
    // Git may check the file out with CRLF line endings on Windows.
    let committed = std::fs::read_to_string(&file)
        .unwrap()
        .replace("\r\n", "\n");
    assert!(
        committed == generated,
        "site/src/reference/cli.md is out of date: regenerate it with \
         `cargo run -p indie-cli -- docs cli --markdown > site/src/reference/cli.md`"
    );
}

#[test]
fn docs_helper_is_hidden_from_help() {
    let out = Command::new(env!("CARGO_BIN_EXE_indie"))
        .arg("--help")
        .output()
        .unwrap();
    let help = String::from_utf8_lossy(&out.stdout);
    assert!(!help.lines().any(|l| l.trim_start().starts_with("docs ")));
}
