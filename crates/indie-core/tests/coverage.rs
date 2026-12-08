//! `indie sim --coverage`. Tests marked `#[ignore]` call real tools (Verilator, native or via
//! WSL) and run with `cargo test -p indie-core --test coverage -- --ignored`.

use std::path::Path;

use indie_core::sim::SimOptions;
use indie_core::{CancelToken, Project, Toolchain, Workspace};
use indie_project::templates;
use indie_tools::coverage::Coverage;

fn counter_project(dir: &Path, simulator: &str, coverage: Option<bool>) -> Project {
    templates::create(dir, "demo", "counter").unwrap();
    let toml = dir.join("indie.toml");
    let mut text = std::fs::read_to_string(&toml).unwrap().replace(
        "simulator = \"icarus\"",
        &format!("simulator = \"{simulator}\""),
    );
    if let Some(c) = coverage {
        text = text.replace(
            "top = \"tb_counter\"",
            &format!("top = \"tb_counter\"\ncoverage = {c}"),
        );
    }
    std::fs::write(&toml, text).unwrap();
    Project::load(dir).unwrap()
}

/// A machine without any tool: coverage must say Verilator is missing.
fn no_tools() -> Toolchain {
    Toolchain::new(
        std::sync::Arc::new(indie_exec::NativeBackend::with_search_dirs(vec![])),
        None,
        Default::default(),
    )
}

#[test]
fn coverage_on_an_icarus_project_uses_verilator_and_says_so_when_it_is_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = Workspace::with_toolchain(
        counter_project(&tmp.path().join("p"), "icarus", None),
        no_tools(),
    );
    let opts = SimOptions {
        coverage: Some(true),
    };
    let err = format!(
        "{:#}",
        ws.sim_with(opts, CancelToken::new(), &|_| {}).unwrap_err()
    );
    assert!(
        err.contains("coverage needs Verilator, which was not found"),
        "{err}"
    );
    assert!(!ws.project.runs_dir().exists());
}

#[test]
fn manifest_coverage_on_an_icarus_project_is_the_same() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = Workspace::with_toolchain(
        counter_project(&tmp.path().join("p"), "icarus", Some(true)),
        no_tools(),
    );
    let err = format!("{:#}", ws.sim(CancelToken::new(), &|_| {}).unwrap_err());
    assert!(
        err.contains("coverage needs Verilator, which was not found"),
        "{err}"
    );
}

#[test]
#[ignore = "needs verilator + verilator_coverage (native or WSL)"]
fn counter_template_coverage_through_verilator() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("p");
    let ws = Workspace::with_toolchain(
        counter_project(&dir, "verilator", None),
        Toolchain::detect(Default::default()),
    );
    let opts = SimOptions {
        coverage: Some(true),
    };
    let r = ws.sim_with(opts, CancelToken::new(), &|_| {}).unwrap();
    assert!(r.ok, "{r:#?}");
    assert_eq!(r.metrics["verdict"], "pass");

    let json = r.run_dir.join("coverage.json");
    assert!(json.is_file(), "coverage.json missing in {:?}", r.run_dir);
    assert!(r.artifacts.iter().any(|a| a.ends_with("coverage.json")));
    let cov: Coverage = serde_json::from_str(&std::fs::read_to_string(&json).unwrap()).unwrap();

    let counter = cov
        .files
        .iter()
        .find(|f| f.path.ends_with("counter.v"))
        .unwrap_or_else(|| panic!("counter.v not in {cov:#?}"));
    assert!(
        counter.path.is_absolute() && counter.path.is_file(),
        "{:?}",
        counter.path
    );
    assert!(counter.lines.values().any(|h| *h > 0), "{counter:#?}");
    assert!(counter.line_pct > 0.0);
    assert!(
        !cov.files.iter().any(|f| f.path.ends_with("tb_counter.v")),
        "testbench is excluded from the report"
    );

    let summary = &r.metrics["coverage"];
    assert_eq!(summary["total_pct"], cov.total_pct);
    assert!(summary["files"][0]["lines_hit"].as_u64().unwrap() > 0);
    assert!(r.summary.contains("coverage"), "{}", r.summary);
}
