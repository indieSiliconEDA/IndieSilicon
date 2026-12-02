use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use indie_exec::NativeBackend;
use indie_project::{Project, templates};
use indie_toolhost::edit::apply_edit;
use indie_toolhost::{CancelToken, Effect, ProposedEdit, ToolHost, ToolResult, call_allowlisted};
use serde_json::{Value, json};

use super::IndieToolHost;
use crate::{Toolchain, Workspace};

mod flow;
mod v2;

const ALL_TOOLS: &[&str] = &[
    "project_info",
    "list_files",
    "read_file",
    "search",
    "lint",
    "simulate",
    "synthesize",
    "run_tests",
    "run_formal",
    "check_equivalence",
    "run_flow",
    "explore_config",
    "read_run",
    "list_signals",
    "read_waveform",
    "read_coverage",
    "list_flow_steps",
    "read_step_log",
    "compare_runs",
    "propose_edit",
    "propose_config_change",
];

/// A toolchain that can't find anything: no PATH, no WSL.
fn empty_toolchain() -> Toolchain {
    Toolchain::new(
        Arc::new(NativeBackend::with_search_dirs(vec![])),
        None,
        Default::default(),
    )
}

fn workspace(dir: &Path, toolchain: Toolchain) -> Workspace {
    templates::create(dir, "demo", "counter").unwrap();
    Workspace::with_toolchain(Project::load(dir).unwrap(), toolchain)
}

/// A counter project with no tools installed, in a temp dir.
fn offline() -> (tempfile::TempDir, Workspace) {
    let tmp = tempfile::tempdir().unwrap();
    let ws = workspace(&tmp.path().join("p"), empty_toolchain());
    (tmp, ws)
}

fn call(host: &IndieToolHost<'_>, name: &str, input: Value) -> ToolResult {
    call_allowlisted(host, name, &input, &CancelToken::new())
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// Every file under `root` with its content hash, for "nothing changed" assertions.
fn snapshot(root: &Path) -> BTreeMap<String, String> {
    walkdir::WalkDir::new(root)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| {
            let rel = e
                .path()
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let sha = indie_toolhost::edit::sha256_hex(&std::fs::read(e.path()).unwrap());
            (rel, sha)
        })
        .collect()
}

#[test]
fn specs_are_the_documented_tools() {
    let (_t, ws) = offline();
    let host = IndieToolHost::new(&ws);
    let specs = host.specs();
    let names: Vec<_> = specs.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ALL_TOOLS);
    let effect = |n: &str| specs.iter().find(|s| s.name == n).unwrap().effect;
    for n in [
        "project_info",
        "list_files",
        "read_file",
        "search",
        "read_run",
        "list_signals",
        "read_waveform",
        "read_coverage",
        "list_flow_steps",
        "read_step_log",
        "compare_runs",
    ] {
        assert_eq!(effect(n), Effect::ReadOnly, "{n}");
    }
    for n in [
        "lint",
        "simulate",
        "synthesize",
        "run_tests",
        "run_formal",
        "check_equivalence",
        "run_flow",
        "explore_config",
    ] {
        assert_eq!(effect(n), Effect::RunsTools, "{n}");
    }
    assert_eq!(effect("propose_edit"), Effect::ProposesChanges);
    assert_eq!(effect("propose_config_change"), Effect::ProposesChanges);
    for s in &specs {
        assert!(
            s.description.len() > 60,
            "{} needs a real description",
            s.name
        );
        assert_eq!(s.input_schema["type"], "object", "{}", s.name);
        assert_eq!(s.input_schema["additionalProperties"], false, "{}", s.name);
        assert!(s.input_schema["required"].is_array(), "{}", s.name);
        assert!(
            s.name.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
            "{}",
            s.name
        );
    }
}

#[test]
fn undeclared_tools_are_refused() {
    let (_t, ws) = offline();
    let host = IndieToolHost::new(&ws);
    for name in ["shell", "run_command", "write_file", "apply_edit", ""] {
        let r = call(&host, name, json!({}));
        assert!(r.is_error && r.content.contains("refused"), "{name}: {r:?}");
    }
}

#[test]
fn bad_input_is_a_clear_error_for_every_tool() {
    let (_t, ws) = offline();
    let host = IndieToolHost::new(&ws);
    for name in ALL_TOOLS {
        let r = call(&host, name, json!({"surprise": 1}));
        assert!(r.is_error, "{name} accepted an unknown field: {r:?}");
        assert!(r.content.contains("unknown field"), "{name}: {}", r.content);
        let r = call(&host, name, json!("text"));
        assert!(
            r.is_error && r.content.contains("JSON object"),
            "{name}: {}",
            r.content
        );
    }
    let cases = [
        ("read_file", json!({})),
        ("read_file", json!({"path": 5})),
        (
            "read_file",
            json!({"path": "rtl/counter.v", "start_line": "1"}),
        ),
        (
            "read_file",
            json!({"path": "rtl/counter.v", "start_line": -3}),
        ),
        (
            "read_file",
            json!({"path": "rtl/counter.v", "start_line": 0}),
        ),
        (
            "read_file",
            json!({"path": "rtl/counter.v", "start_line": 5, "end_line": 2}),
        ),
        ("search", json!({})),
        ("search", json!({"pattern": ""})),
        ("search", json!({"pattern": "x", "regex": "yes"})),
        ("search", json!({"pattern": "(", "regex": true})),
        ("search", json!({"pattern": "x", "glob": "[a"})),
        ("list_files", json!({"limit": "ten"})),
        ("list_files", json!({"glob": 3})),
        ("read_run", json!({})),
        ("read_run", json!({"op": "../x"})),
        ("simulate", json!({"coverage": "yes"})),
        ("read_run", json!({"op": "sim", "run_id": "a/b"})),
        ("propose_edit", json!({"path": "rtl/a.v"})),
        (
            "propose_edit",
            json!({"path": "rtl/a.v", "new_content": 1, "rationale": "r"}),
        ),
        (
            "propose_edit",
            json!({"path": "rtl/a.v", "new_content": "x", "rationale": "  "}),
        ),
    ];
    for (name, input) in cases {
        let r = call(&host, name, input.clone());
        assert!(r.is_error, "{name} {input} should be rejected: {r:?}");
    }
    // null is an empty object for tools without parameters.
    let r = call_allowlisted(&host, "project_info", &Value::Null, &CancelToken::new());
    assert!(!r.is_error, "{r:?}");
}

#[test]
fn a_cancelled_token_stops_every_tool_before_it_starts() {
    let (_t, ws) = offline();
    let host = IndieToolHost::new(&ws);
    let cancel = CancelToken::new();
    cancel.cancel();
    for name in ALL_TOOLS {
        let r = call_allowlisted(&host, name, &json!({}), &cancel);
        assert!(
            r.is_error && r.content.contains("cancelled"),
            "{name}: {r:?}"
        );
    }
    assert!(!ws.project.runs_dir().exists());
}

#[test]
fn project_info_describes_the_counter_project() {
    let (_t, ws) = offline();
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "project_info", json!({}));
    assert!(!r.is_error, "{r:?}");
    assert!(
        r.content.contains("project: demo (top module: counter)"),
        "{}",
        r.content
    );
    assert!(r.content.contains("rtl/counter.v"));
    assert!(r.content.contains("tb/tb_counter.v"));
    assert!(r.content.contains("iverilog: not found"));
    let d = r.data.unwrap();
    assert_eq!(d["top"], "counter");
    assert_eq!(d["sim"]["simulator"], "icarus");
    assert_eq!(d["sim"]["top"], "tb_counter");
    assert_eq!(d["sources"]["rtl_files"], json!(["rtl/counter.v"]));
    assert_eq!(d["backends"]["yosys"]["found"], false);
}

#[test]
fn list_files_filters_and_hides_generated_and_secret_dirs() {
    let (_t, ws) = offline();
    let root = ws.project.root().to_path_buf();
    write(&root, "runs/sim/x/run.json", "{}");
    write(&root, ".git/config", "[core]");
    write(&root, "target/debug/junk", "x");
    write(&root, ".env", "KEY=secret");
    write(&root, "rtl/extra.sv", "module e; endmodule\n");
    let host = IndieToolHost::new(&ws);

    let all = call(&host, "list_files", json!({}));
    assert!(!all.is_error);
    for hidden in ["runs/", ".git/", "target/", ".env"] {
        assert!(
            !all.content.contains(hidden),
            "{hidden} leaked:\n{}",
            all.content
        );
    }
    assert!(all.content.contains("rtl/counter.v"));
    assert!(all.content.contains("indie.toml"));

    let sv = call(&host, "list_files", json!({"glob": "**/*.sv"}));
    assert!(sv.content.starts_with("rtl/extra.sv"), "{}", sv.content);
    assert!(!sv.content.contains("counter.v"));
    assert_eq!(sv.data.unwrap()["total"], 1);

    let none = call(&host, "list_files", json!({"glob": "*.nothing"}));
    assert!(!none.is_error && none.content.contains("no files match"));
}

#[test]
fn list_files_is_capped_with_a_marker() {
    let (_t, ws) = offline();
    for i in 0..30 {
        write(ws.project.root(), &format!("rtl/gen/m{i:02}.v"), "");
    }
    let host = IndieToolHost::new(&ws);
    let r = call(
        &host,
        "list_files",
        json!({"glob": "rtl/gen/*", "limit": 10}),
    );
    assert_eq!(r.content.lines().count(), 11, "{}", r.content);
    assert!(
        r.content.ends_with("[truncated: 20 more lines]"),
        "{}",
        r.content
    );
    let d = r.data.unwrap();
    assert_eq!(d["total"], 30);
    assert_eq!(d["truncated"], true);
}

#[test]
fn read_file_reads_ranges_and_reports_the_hash() {
    let (_t, ws) = offline();
    let host = IndieToolHost::new(&ws);
    let whole = std::fs::read_to_string(ws.project.root().join("rtl/counter.v")).unwrap();
    let r = call(&host, "read_file", json!({"path": "rtl/counter.v"}));
    assert!(!r.is_error);
    assert_eq!(r.content, whole.lines().collect::<Vec<_>>().join("\n"));
    let d = r.data.unwrap();
    assert_eq!(d["total_lines"], whole.lines().count());
    assert_eq!(
        d["sha256"],
        indie_toolhost::edit::sha256_hex(whole.as_bytes())
    );

    let r = call(
        &host,
        "read_file",
        json!({"path": "rtl/counter.v", "start_line": 2, "end_line": 3}),
    );
    let expect: Vec<_> = whole.lines().skip(1).take(2).collect();
    assert_eq!(r.content, expect.join("\n"));
    assert_eq!(r.data.unwrap()["end_line"], 3);

    // Backslashes and ./ are fine; they stay inside the project.
    assert!(!call(&host, "read_file", json!({"path": "./rtl/counter.v"})).is_error);

    let past = call(
        &host,
        "read_file",
        json!({"path": "rtl/counter.v", "start_line": 9999}),
    );
    assert!(past.is_error && past.content.contains("past the end"));
}

#[test]
fn read_file_truncates_long_files_and_says_how_to_continue() {
    let (_t, ws) = offline();
    let text: String = (1..=3000).map(|i| format!("line {i}\n")).collect();
    write(ws.project.root(), "rtl/big.v", &text);
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "read_file", json!({"path": "rtl/big.v"}));
    assert!(!r.is_error);
    assert!(r.content.len() < 21_000, "{} bytes", r.content.len());
    let d = r.data.clone().unwrap();
    assert_eq!(d["truncated"], true);
    let last = d["end_line"].as_u64().unwrap();
    assert!(last < 3000);
    let omitted = 3000 - last;
    assert!(
        r.content
            .contains(&format!("[truncated: {omitted} more lines]")),
        "{}",
        &r.content[r.content.len() - 120..]
    );
    assert!(r.content.contains(&format!("start_line={}", last + 1)));
    // Continuing returns the rest.
    let r2 = call(
        &host,
        "read_file",
        json!({"path": "rtl/big.v", "start_line": last + 1}),
    );
    assert!(r2.content.starts_with(&format!("line {}", last + 1)));
}

#[test]
fn read_file_refuses_binary_oversized_directories_and_secrets() {
    let (_t, ws) = offline();
    let root = ws.project.root().to_path_buf();
    std::fs::write(root.join("blob.bin"), [0u8, 159, 146, 150]).unwrap();
    std::fs::write(root.join("zero.txt"), "a\0b").unwrap();
    std::fs::write(root.join("huge.v"), vec![b'a'; 5 * 1024 * 1024]).unwrap();
    write(&root, ".git/config", "[core]");
    write(&root, ".env", "KEY=secret");
    write(&root, "sub/.env.local", "KEY=secret");
    write(&root, "empty.v", "");
    let host = IndieToolHost::new(&ws);
    for (path, needle) in [
        ("blob.bin", "not UTF-8"),
        ("zero.txt", "not UTF-8"),
        ("huge.v", "too large"),
        ("rtl", "directory"),
        ("missing.v", "does not exist"),
        (".git/config", "refused"),
        (".env", "refused"),
        ("sub/.env.local", "refused"),
    ] {
        let r = call(&host, "read_file", json!({"path": path}));
        assert!(
            r.is_error && r.content.contains(needle),
            "{path}: {}",
            r.content
        );
    }
    let r = call(&host, "read_file", json!({"path": "empty.v"}));
    assert!(!r.is_error && r.content.contains("empty"));
}

#[test]
fn path_escapes_are_refused_by_every_path_tool() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = workspace(&tmp.path().join("p"), empty_toolchain());
    std::fs::write(tmp.path().join("secret.txt"), "outside the project").unwrap();
    let abs_outside = tmp.path().join("secret.txt").to_string_lossy().into_owned();
    let host = IndieToolHost::new(&ws);
    for bad in [
        "../secret.txt",
        "rtl/../../secret.txt",
        "..\\secret.txt",
        abs_outside.as_str(),
        "/etc/passwd",
        "C:\\Windows\\win.ini",
    ] {
        let r = call(&host, "read_file", json!({"path": bad}));
        assert!(
            r.is_error && r.content.contains("refused"),
            "read {bad}: {r:?}"
        );
        let r = call(
            &host,
            "propose_edit",
            json!({"path": bad, "new_content": "x", "rationale": "r"}),
        );
        assert!(
            r.is_error && r.content.contains("refused"),
            "propose {bad}: {r:?}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("secret.txt")).unwrap(),
        "outside the project"
    );
    assert!(!tmp.path().join("evil.v").exists());
    for bad in ["../x", "a/b", ".."] {
        assert!(call(&host, "read_run", json!({"op": bad})).is_error);
    }
}

/// Creates a directory symlink, or returns false where the OS/user can't.
fn try_symlink_dir(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    let r = std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    let r = std::os::windows::fs::symlink_dir(target, link);
    #[cfg(not(any(unix, windows)))]
    let r: std::io::Result<()> = Err(std::io::ErrorKind::Unsupported.into());
    r.is_ok()
}

#[test]
fn a_symlink_out_of_the_project_cannot_be_read_listed_or_edited() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = workspace(&tmp.path().join("p"), empty_toolchain());
    let outside = tmp.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), "TOPSECRET").unwrap();
    if !try_symlink_dir(&outside, &ws.project.root().join("link")) {
        eprintln!("skipped: cannot create symlinks here");
        return;
    }
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "read_file", json!({"path": "link/secret.txt"}));
    assert!(r.is_error && r.content.contains("refused"), "{r:?}");
    let r = call(
        &host,
        "propose_edit",
        json!({"path": "link/new.v", "new_content": "x", "rationale": "r"}),
    );
    assert!(r.is_error && r.content.contains("refused"), "{r:?}");
    assert!(!outside.join("new.v").exists());
    // Tree walks don't follow the link either.
    let r = call(&host, "list_files", json!({}));
    assert!(!r.content.contains("secret.txt"), "{}", r.content);
    let r = call(&host, "search", json!({"pattern": "TOPSECRET"}));
    assert!(r.content.contains("no matches"), "{}", r.content);
}

#[test]
fn search_finds_literals_and_regexes_with_file_and_line() {
    let (_t, ws) = offline();
    write(ws.project.root(), ".env", "count=secret\n");
    let host = IndieToolHost::new(&ws);

    let r = call(&host, "search", json!({"pattern": "count"}));
    assert!(!r.is_error);
    assert!(r.content.contains("rtl/counter.v:"), "{}", r.content);
    assert!(!r.content.contains(".env"), "{}", r.content);
    for line in r.content.lines() {
        let mut parts = line.splitn(3, ':');
        let _file = parts.next().unwrap();
        assert!(parts.next().unwrap().parse::<u32>().is_ok(), "{line}");
    }
    let d = r.data.unwrap();
    assert!(d["total_matches"].as_u64().unwrap() >= 2);
    assert!(d["matches"][0]["file"].is_string());

    // Literal: regex metacharacters are not special.
    let r = call(&host, "search", json!({"pattern": "c.unt"}));
    assert!(r.content.contains("no matches"));
    let r = call(&host, "search", json!({"pattern": "c.unt", "regex": true}));
    assert!(r.content.contains("rtl/counter.v:"));

    // Case and glob.
    let r = call(
        &host,
        "search",
        json!({"pattern": "MODULE", "case_sensitive": false, "glob": "rtl/*.v"}),
    );
    assert!(
        r.content.contains("rtl/counter.v:") && !r.content.contains("tb/"),
        "{}",
        r.content
    );
    let r = call(&host, "search", json!({"pattern": "MODULE"}));
    assert!(r.content.contains("no matches"));
}

#[test]
fn search_results_are_capped_with_a_marker() {
    let (_t, ws) = offline();
    let text: String = (0..300).map(|i| format!("wire needle_{i};\n")).collect();
    write(ws.project.root(), "rtl/many.v", &text);
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "search", json!({"pattern": "needle", "limit": 20}));
    assert!(
        r.content.ends_with("[truncated: 280 more lines]"),
        "{}",
        r.content
    );
    assert_eq!(r.content.lines().count(), 21);
    let r = call(&host, "search", json!({"pattern": "needle"}));
    assert!(r.content.contains("[truncated: 250 more lines]"));
    assert!(r.content.len() < 20_500);
}

#[test]
fn propose_edit_never_writes_and_apply_then_goes_stale() {
    let (_t, ws) = offline();
    let host = IndieToolHost::new(&ws);
    let path = "rtl/counter.v";
    let original = std::fs::read_to_string(ws.project.root().join(path)).unwrap();
    assert!(
        original.contains("count + 1'b1"),
        "template changed; update this test"
    );
    let new_content = original.replace("count + 1'b1", "count + 2'd2");
    let before = snapshot(ws.project.root());

    let r = call(
        &host,
        "propose_edit",
        json!({"path": path, "new_content": new_content, "rationale": "step by two"}),
    );
    assert!(!r.is_error, "{r:?}");
    assert!(r.content.contains("Nothing was written"));
    assert!(r.content.contains("-") && r.content.contains("+") && r.content.contains("2'd2"));
    assert_eq!(
        snapshot(ws.project.root()),
        before,
        "propose_edit touched the disk"
    );

    let edit: ProposedEdit = serde_json::from_value(r.data.unwrap()).unwrap();
    assert_eq!(edit.path, path);
    assert_eq!(edit.rationale, "step by two");
    assert_eq!(edit.new_content, new_content);
    assert!(edit.original_sha256.is_some());

    apply_edit(ws.project.root(), &edit).unwrap();
    assert_eq!(
        std::fs::read_to_string(ws.project.root().join(path)).unwrap(),
        new_content
    );
    assert!(
        apply_edit(ws.project.root(), &edit).is_err(),
        "a second apply must be refused as stale"
    );
}

#[test]
fn propose_edit_handles_new_files_noops_and_protected_paths() {
    let (_t, ws) = offline();
    let host = IndieToolHost::new(&ws);
    let before = snapshot(ws.project.root());

    let r = call(
        &host,
        "propose_edit",
        json!({"path": "tb/new_tb.v", "new_content": "module t; endmodule\n", "rationale": "add tb"}),
    );
    assert!(!r.is_error && r.content.contains("new file"), "{r:?}");
    let edit: ProposedEdit = serde_json::from_value(r.data.unwrap()).unwrap();
    assert_eq!(edit.original_sha256, None);

    let same = std::fs::read_to_string(ws.project.root().join("rtl/counter.v")).unwrap();
    let r = call(
        &host,
        "propose_edit",
        json!({"path": "rtl/counter.v", "new_content": same, "rationale": "nothing"}),
    );
    assert!(
        r.is_error && r.content.contains("would not change"),
        "{r:?}"
    );

    for bad in ["runs/sim/x/run.json", ".git/hooks/pre-commit", ".env"] {
        let r = call(
            &host,
            "propose_edit",
            json!({"path": bad, "new_content": "x", "rationale": "r"}),
        );
        assert!(r.is_error && r.content.contains("refused"), "{bad}: {r:?}");
    }
    let r = call(
        &host,
        "propose_edit",
        json!({"path": "rtl/x.v", "new_content": "a".repeat(2 * 1024 * 1024), "rationale": "r"}),
    );
    assert!(r.is_error && r.content.contains("too large"));
    assert_eq!(snapshot(ws.project.root()), before);
}

#[test]
fn no_tool_writes_to_the_project_when_tools_are_missing() {
    // Every tool called with valid input and no EDA tools installed: nothing on disk changes,
    // not even an empty run directory.
    let (_t, ws) = offline();
    let host = IndieToolHost::new(&ws);
    for s in host.specs() {
        assert!(
            matches!(
                s.effect,
                Effect::ReadOnly | Effect::RunsTools | Effect::ProposesChanges
            ),
            "{} has an effect that writes",
            s.name
        );
    }
    let before = snapshot(ws.project.root());
    let inputs = [
        ("project_info", json!({})),
        ("list_files", json!({})),
        ("read_file", json!({"path": "rtl/counter.v"})),
        ("search", json!({"pattern": "module"})),
        ("lint", json!({})),
        ("simulate", json!({})),
        ("synthesize", json!({})),
        ("read_run", json!({"op": "sim"})),
        ("run_tests", json!({})),
        ("run_formal", json!({})),
        ("check_equivalence", json!({})),
        ("list_signals", json!({})),
        ("read_waveform", json!({"signals": ["tb.count"]})),
        ("read_coverage", json!({})),
        (
            "propose_edit",
            json!({"path": "rtl/counter.v", "new_content": "module counter; endmodule\n", "rationale": "r"}),
        ),
    ];
    for (name, input) in inputs {
        let _ = call(&host, name, input);
    }
    assert_eq!(snapshot(ws.project.root()), before);
    assert!(!ws.project.runs_dir().exists());
}

#[test]
fn operations_report_a_missing_tool_as_a_tool_error() {
    let (_t, ws) = offline();
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "lint", json!({}));
    assert!(
        r.is_error && r.content.contains("Verilator or Icarus"),
        "{}",
        r.content
    );
    let r = call(&host, "simulate", json!({}));
    assert!(
        r.is_error && r.content.contains("iverilog not found"),
        "{}",
        r.content
    );
    let r = call(&host, "synthesize", json!({}));
    assert!(
        r.is_error && r.content.contains("yosys not found"),
        "{}",
        r.content
    );
    let r = call(&host, "simulate", json!({"testbench": "x"}));
    assert!(r.is_error && r.content.contains("unknown field"));
}

/// Writes a run record shaped like `RunRecord` serializes.
fn fake_run(root: &Path, op: &str, id: &str, summary: &str, ok: bool) {
    let dir = root.join("runs").join(op).join(id);
    let diags: Vec<Value> = (0..60)
        .map(|i| {
            json!({
                "severity": if i == 59 { "error" } else { "warning" },
                "tool": "verilator",
                "file": root.join("rtl/counter.v").to_string_lossy(),
                "line": i + 1,
                "column": 3,
                "code": "UNUSED",
                "message": format!("problem {i}"),
            })
        })
        .collect();
    let record = json!({
        "op": op, "ok": ok, "summary": summary, "run_dir": dir.to_string_lossy(),
        "started": "2026-01-01T00:00:00+00:00", "duration_ms": 12,
        "commands": [{"tool": "verilator", "backend": "native", "argv": [], "exit_code": 1,
                      "duration_ms": 5, "timed_out": false, "cancelled": false}],
        "diagnostics": diags, "metrics": {"tool": "verilator"}, "artifacts": [],
    });
    write(&dir, "run.json", &record.to_string());
    let log: String = (0..200).map(|i| format!("log line {i}\n")).collect();
    write(&dir, "log.txt", &log);
    write(dir.parent().unwrap(), "latest", id);
}

#[test]
fn read_run_summarizes_latest_and_specific_runs() {
    let (_t, ws) = offline();
    let root = ws.project.root().to_path_buf();
    let host = IndieToolHost::new(&ws);

    let none = call(&host, "read_run", json!({"op": "sim"}));
    assert!(
        none.is_error && none.content.contains("no 'sim' runs"),
        "{}",
        none.content
    );

    fake_run(&root, "lint", "20260101-000001", "first run", false);
    fake_run(&root, "lint", "20260101-000002", "second run", true);
    let r = call(&host, "read_run", json!({"op": "lint"}));
    assert!(!r.is_error, "{r:?}");
    assert!(
        r.content.contains("run id: 20260101-000002"),
        "{}",
        r.content
    );
    assert!(r.content.contains("second run"));
    assert!(
        r.content.contains("run: runs/lint/20260101-000002"),
        "{}",
        r.content
    );
    assert_eq!(r.data.as_ref().unwrap()["summary"], "second run");

    let r = call(
        &host,
        "read_run",
        json!({"op": "lint", "run_id": "20260101-000001"}),
    );
    assert!(
        r.content.contains("first run") && r.content.contains("[FAILED]"),
        "{}",
        r.content
    );
    // Errors sort first and the list is capped with a marker; paths are project-relative.
    assert!(
        r.content
            .contains("diagnostics: 1 error(s), 59 warning(s), 60 total"),
        "{}",
        r.content
    );
    let first_diag = r
        .content
        .lines()
        .find(|l| l.starts_with("  error"))
        .unwrap();
    assert!(
        first_diag.contains("rtl/counter.v:60:3: problem 59 [UNUSED]"),
        "{first_diag}"
    );
    assert!(
        r.content.contains("[truncated: 10 more lines]"),
        "{}",
        r.content
    );
    // The log tail ends with the last log line and marks the cut.
    assert!(r.content.contains("log line 199"));
    assert!(!r.content.contains("log line 0\n"));

    let r = call(&host, "read_run", json!({"op": "lint", "run_id": "nope"}));
    assert!(
        r.is_error && r.content.contains("20260101-000002"),
        "{}",
        r.content
    );
}

// ---- tests that need real tools: `cargo test -p indie-core -- --ignored` ----

fn real_workspace(dir: &Path) -> Workspace {
    workspace(dir, Toolchain::detect(Default::default()))
}

#[test]
#[ignore = "needs verilator or iverilog"]
fn lint_runs_and_reports_clean_and_broken_designs() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = real_workspace(&tmp.path().join("p"));
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "lint", json!({}));
    assert!(!r.is_error, "{r:?}");
    assert!(r.content.contains("[ok]"), "{}", r.content);
    let d = r.data.unwrap();
    assert_eq!(d["op"], "lint");
    assert_eq!(d["ok"], true);

    let rtl = ws.project.root().join("rtl/counter.v");
    let src = std::fs::read_to_string(&rtl).unwrap();
    std::fs::write(&rtl, src.replace("endmodule", "endmodul")).unwrap();
    let r = call(&host, "lint", json!({}));
    assert!(!r.is_error, "a lint failure is a normal result: {r:?}");
    assert!(r.content.contains("[FAILED]"), "{}", r.content);
    assert!(r.content.contains("rtl/counter.v:"), "{}", r.content);
    assert_eq!(r.data.unwrap()["ok"], false);
}

#[test]
#[ignore = "needs iverilog + vvp"]
fn simulate_reports_pass_and_fail_and_read_run_finds_the_record() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = real_workspace(&tmp.path().join("p"));
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "simulate", json!({}));
    assert!(!r.is_error, "{r:?}");
    assert!(
        r.content.contains("PASS") && r.content.contains("--- end of log ---"),
        "{}",
        r.content
    );
    let d = r.data.unwrap();
    assert_eq!(d["metrics"]["verdict"], "pass");

    let again = call(&host, "read_run", json!({"op": "sim"}));
    assert!(!again.is_error, "{again:?}");
    assert!(again.content.contains("PASS"), "{}", again.content);
    assert_eq!(again.data.unwrap()["summary"], d["summary"]);

    let rtl = ws.project.root().join("rtl/counter.v");
    let src = std::fs::read_to_string(&rtl).unwrap();
    std::fs::write(&rtl, src.replace("count + 1'b1", "count + 2'd2")).unwrap();
    let r = call(&host, "simulate", json!({}));
    assert!(!r.is_error, "a failing testbench is a normal result: {r:?}");
    assert!(
        r.content.contains("FAIL") && r.content.contains("[FAILED]"),
        "{}",
        r.content
    );
    assert_eq!(r.data.unwrap()["metrics"]["verdict"], "fail");

    // Propose the fix, apply it, and the simulation passes again.
    let r = call(
        &host,
        "propose_edit",
        json!({"path": "rtl/counter.v", "new_content": src, "rationale": "restore"}),
    );
    let edit: ProposedEdit = serde_json::from_value(r.data.unwrap()).unwrap();
    apply_edit(ws.project.root(), &edit).unwrap();
    let r = call(&host, "simulate", json!({}));
    assert_eq!(r.data.unwrap()["metrics"]["verdict"], "pass");
}

#[test]
#[ignore = "needs yosys (INDIE_TOOL_PATH to a yowasp-yosys venv is fine)"]
fn synthesize_reports_cell_statistics() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = real_workspace(&tmp.path().join("p"));
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "synthesize", json!({}));
    assert!(!r.is_error, "{r:?}");
    assert!(
        r.content.contains("cells") && r.content.contains("[ok]"),
        "{}",
        r.content
    );
    let d = r.data.unwrap();
    assert!(d["metrics"]["stats"]["cells"].as_u64().unwrap() > 0);
    assert!(d["metrics"]["stats"]["cells_by_type"].is_object());
}

#[test]
#[ignore = "needs iverilog + vvp"]
fn a_cancelled_run_is_reported_as_cancelled() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = real_workspace(&tmp.path().join("p"));
    // A testbench that never finishes.
    write(
        ws.project.root(),
        "tb/tb_counter.v",
        "module tb_counter; initial begin #1 ; forever #1 ; end endmodule\n",
    );
    let host = IndieToolHost::new(&ws);
    let cancel = CancelToken::new();
    let c2 = cancel.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        c2.cancel();
    });
    let started = std::time::Instant::now();
    let r = call_allowlisted(&host, "simulate", &json!({}), &cancel);
    t.join().unwrap();
    assert!(r.is_error && r.content.starts_with("cancelled"), "{r:?}");
    assert!(started.elapsed() < std::time::Duration::from_secs(60));
}
