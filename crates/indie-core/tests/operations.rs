//! Operation tests. Tests marked `#[ignore]` call real tools found by `Toolchain::detect`
//! and run with `cargo test -- --ignored`.

use std::path::Path;
use std::sync::Arc;

use indie_core::{CancelToken, Project, Severity, Toolchain, Workspace};
use indie_exec::NativeBackend;
use indie_project::templates;

fn counter_project(dir: &Path) -> Project {
    templates::create(dir, "demo", "counter").unwrap();
    Project::load(dir).unwrap()
}

/// A toolchain that can't find anything: no PATH, no WSL.
fn empty_toolchain() -> Toolchain {
    Toolchain::new(
        Arc::new(NativeBackend::with_search_dirs(vec![])),
        None,
        Default::default(),
    )
}

#[test]
fn missing_simulator_is_a_clear_error_and_leaves_no_run_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = Workspace::with_toolchain(counter_project(&tmp.path().join("p")), empty_toolchain());
    let err = ws.sim(CancelToken::new(), &|_| {}).unwrap_err().to_string();
    assert!(err.contains("iverilog not found"), "{err}");
    assert!(!ws.project.runs_dir().exists());
}

#[test]
fn missing_lint_tool_mentions_both_options() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = Workspace::with_toolchain(counter_project(&tmp.path().join("p")), empty_toolchain());
    let err = ws
        .lint(CancelToken::new(), &|_| {})
        .unwrap_err()
        .to_string();
    assert!(err.contains("Verilator or Icarus"), "{err}");
}

#[test]
#[ignore = "needs iverilog + vvp"]
fn counter_template_simulates_and_records_run() {
    let tmp = tempfile::tempdir().unwrap();
    let p = counter_project(&tmp.path().join("p"));
    let ws = Workspace::with_toolchain(p, Toolchain::detect(Default::default()));
    let r = ws.sim(CancelToken::new(), &|_| {}).unwrap();
    assert!(r.ok, "{r:#?}");
    assert_eq!(r.metrics["verdict"], "pass");
    assert!(r.run_dir.join("run.json").is_file());
    assert!(r.artifacts.iter().any(|a| a.ends_with("waves.vcd")));
    assert_eq!(ws.latest_run("sim").unwrap()["ok"], true);
}

#[test]
#[ignore = "needs verilator (5.x, with --binary)"]
fn verilator_sim_of_the_counter_template_writes_waves_vcd() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("p");
    counter_project(&dir);
    let toml = std::fs::read_to_string(dir.join("indie.toml")).unwrap();
    std::fs::write(
        dir.join("indie.toml"),
        toml.replace("simulator = \"icarus\"", "simulator = \"verilator\""),
    )
    .unwrap();
    let ws = Workspace::with_toolchain(
        Project::load(&dir).unwrap(),
        Toolchain::detect(Default::default()),
    );
    let r = ws.sim(CancelToken::new(), &|_| {}).unwrap();
    assert!(r.ok, "{r:#?}");
    assert_eq!(r.metrics["simulator"], "verilator");
    assert!(
        r.artifacts.iter().any(|a| a.ends_with("waves.vcd")),
        "{:?}",
        r.artifacts
    );
}

#[test]
#[ignore = "needs iverilog + vvp"]
fn functional_bug_fails_simulation() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("p");
    let p = counter_project(&dir);
    let rtl = dir.join("rtl/counter.v");
    let src = std::fs::read_to_string(&rtl).unwrap();
    std::fs::write(&rtl, src.replace("count + 1'b1", "count + 2'd2")).unwrap();
    let ws = Workspace::with_toolchain(p, Toolchain::detect(Default::default()));
    let r = ws.sim(CancelToken::new(), &|_| {}).unwrap();
    assert!(!r.ok);
    assert_eq!(r.metrics["verdict"], "fail");
}

#[test]
#[ignore = "needs verilator or iverilog"]
fn syntax_error_is_reported_with_host_path_and_line() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("p");
    let p = counter_project(&dir);
    let rtl = dir.join("rtl/counter.v");
    let src = std::fs::read_to_string(&rtl).unwrap();
    std::fs::write(&rtl, src.replace("count + 1'b1;", "count + 1'b1")).unwrap();
    let ws = Workspace::with_toolchain(p, Toolchain::detect(Default::default()));
    let r = ws.lint(CancelToken::new(), &|_| {}).unwrap();
    assert!(!r.ok);
    let e = r
        .diagnostics
        .iter()
        .find(|d| d.severity == Severity::Error)
        .expect("an error diagnostic");
    let file = e.file.as_ref().expect("error has a file");
    assert!(
        dunce_eq(file, &rtl),
        "diagnostic path {file:?} should be the host path {rtl:?}"
    );
    assert!(e.line.is_some());
}

fn dunce_eq(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        std::fs::canonicalize(p)
            .unwrap_or_else(|_| p.to_path_buf())
            .to_string_lossy()
            .to_lowercase()
    };
    norm(a) == norm(b)
}
