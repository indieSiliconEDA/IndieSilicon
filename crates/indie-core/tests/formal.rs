//! `indie formal` end to end with a fake `sby` that replays real SBY logs (always run), and
//! with the real tools (`--ignored`; needs sby, yosys and a solver, e.g. OSS CAD Suite via
//! `INDIE_OSS_CAD_SUITE`).

use std::path::Path;
use std::sync::Arc;

use indie_core::formal::FormalOptions;
use indie_core::{CancelToken, Workspace};
use indie_exec::{NativeBackend, Toolchain};
use indie_project::{FormalMode, Project, templates};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../indie-tools/tests/fixtures");

fn new_project(dir: &Path) -> Project {
    templates::create(dir, "chip", "counter_formal").unwrap();
    Project::load(dir).unwrap()
}

/// A fake `sby`: replays `out_<task>.txt` from its own directory, and for `bmc` also creates
/// the counterexample trace and exits with sby's FAIL code.
fn fake_sby(bin: &Path) {
    std::fs::create_dir_all(bin).unwrap();
    for (task, fixture) in [
        ("bmc", "sby_fail_bmc.txt"),
        ("prove", "sby_pass_prove.txt"),
        ("cover", "sby_pass_cover.txt"),
    ] {
        std::fs::copy(
            Path::new(FIXTURES).join(fixture),
            bin.join(format!("out_{task}.txt")),
        )
        .unwrap();
    }
    #[cfg(windows)]
    std::fs::write(
        bin.join("sby.cmd"),
        "@echo off\r\n\
         if \"%3\"==\"bmc\" (mkdir formal_bmc\\engine_0 2>nul & echo trace> formal_bmc\\engine_0\\trace.vcd)\r\n\
         type \"%~dp0out_%3.txt\"\r\n\
         if \"%3\"==\"bmc\" exit /b 2\r\n\
         exit /b 0\r\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = bin.join("sby");
        std::fs::write(
            &path,
            "#!/bin/sh\n\
             d=$(dirname \"$0\")\n\
             if [ \"$3\" = bmc ]; then mkdir -p formal_bmc/engine_0; echo trace > formal_bmc/engine_0/trace.vcd; fi\n\
             cat \"$d/out_$3.txt\"\n\
             [ \"$3\" = bmc ] && exit 2\n\
             exit 0\n",
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn replays_logs_into_diagnostics_artifacts_and_metrics() {
    let tmp = tempfile::tempdir().unwrap();
    let proj_dir = tmp.path().join("chip");
    let project = new_project(&proj_dir);
    let bin = tmp.path().join("bin");
    fake_sby(&bin);
    let toolchain = Toolchain::new(
        Arc::new(NativeBackend::with_search_dirs(vec![bin])),
        None,
        Default::default(),
    );
    let ws = Workspace::with_toolchain(project, toolchain);

    let rec = ws.formal(CancelToken::new(), &|_| {}).unwrap();
    assert!(!rec.ok, "{rec:#?}");
    assert_eq!(rec.commands.len(), 3);
    assert!(rec.summary.contains("bmc: FAIL"), "{}", rec.summary);
    assert!(
        rec.summary.contains("prove: proved by induction"),
        "{}",
        rec.summary
    );
    assert!(rec.summary.contains("cover: 1 cover"), "{}", rec.summary);

    assert_eq!(rec.diagnostics.len(), 1, "{:#?}", rec.diagnostics);
    let d = &rec.diagnostics[0];
    assert_eq!(d.line, Some(44));
    assert!(
        d.file.as_ref().unwrap().ends_with("rtl/counter.v"),
        "{:?}",
        d.file
    );
    assert!(d.file.as_ref().unwrap().starts_with(ws.project.root()));

    let trace = rec.run_dir.join("formal_bmc/engine_0/trace.vcd");
    assert!(rec.artifacts.contains(&trace), "{:#?}", rec.artifacts);

    let tasks = rec.metrics["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 3);
    assert_eq!(tasks[0]["verdict"], "fail");
    assert_eq!(tasks[0]["failures"][0]["step"], 6);
    assert_eq!(tasks[1]["verdict"], "pass");
    assert_eq!(tasks[1]["proved_by_induction"], true);

    // The generated .sby points at project files relative to the run directory.
    let sby = std::fs::read_to_string(rec.run_dir.join("formal.sby")).unwrap();
    assert!(sby.contains("[tasks]\nbmc\nprove\ncover\n"), "{sby}");
    assert!(
        sby.contains("rtl/counter.v ../../../rtl/counter.v"),
        "{sby}"
    );
    assert!(sby.contains("prep -top counter"), "{sby}");
    assert!(ws.latest_run("formal").is_some());
}

#[test]
fn mode_override_runs_only_that_task() {
    let tmp = tempfile::tempdir().unwrap();
    let project = new_project(&tmp.path().join("chip"));
    let bin = tmp.path().join("bin");
    fake_sby(&bin);
    let toolchain = Toolchain::new(
        Arc::new(NativeBackend::with_search_dirs(vec![bin])),
        None,
        Default::default(),
    );
    let ws = Workspace::with_toolchain(project, toolchain);
    let opts = FormalOptions {
        modes: Some(vec![FormalMode::Prove]),
        depth: Some(7),
        engine: Some("abc pdr".into()),
    };
    let rec = ws.formal_with(&opts, CancelToken::new(), &|_| {}).unwrap();
    assert!(rec.ok, "{rec:#?}");
    assert_eq!(rec.commands.len(), 1);
    let sby = std::fs::read_to_string(rec.run_dir.join("formal.sby")).unwrap();
    assert!(sby.contains("[tasks]\nprove\n"), "{sby}");
    assert!(sby.contains("prove: depth 7"), "{sby}");
    assert!(sby.contains("[engines]\nabc pdr\n"), "{sby}");
}

#[test]
fn missing_sby_is_a_clear_error_and_leaves_no_run_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let project = new_project(&tmp.path().join("chip"));
    let toolchain = Toolchain::new(
        Arc::new(NativeBackend::with_search_dirs(vec![])),
        None,
        Default::default(),
    );
    let ws = Workspace::with_toolchain(project, toolchain);
    let err = ws.formal(CancelToken::new(), &|_| {}).unwrap_err();
    assert!(err.to_string().contains("sby not found"), "{err}");
    assert!(!ws.project.runs_dir().join("formal").exists());
}

// ---- real tools --------------------------------------------------------------------------

/// Edits the template's commented-out wrong claim into a live one.
fn enable_failing_assert(dir: &Path) {
    let p = dir.join("rtl/counter.v");
    let text = std::fs::read_to_string(&p).unwrap();
    let text = text.replace("// assert (count != 5);", "assert (count != 5);");
    assert!(text.contains("\n        assert (count != 5);"));
    std::fs::write(p, text).unwrap();
}

#[test]
#[ignore = "needs sby, yosys and a solver (OSS CAD Suite)"]
fn real_template_proves() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("chip");
    new_project(&dir);
    let ws = Workspace::open(&dir).unwrap();
    let rec = ws.formal(CancelToken::new(), &|_| {}).unwrap();
    assert!(rec.ok, "{rec:#?}");
    assert!(rec.diagnostics.is_empty(), "{:#?}", rec.diagnostics);
    let tasks = rec.metrics["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 3);
    assert!(tasks.iter().all(|t| t["verdict"] == "pass"));
    assert_eq!(tasks[1]["proved_by_induction"], true);
    // Cover mode writes a trace for the reached statement.
    assert!(
        rec.artifacts
            .iter()
            .any(|a| a.extension().is_some_and(|e| e == "vcd"))
    );
}

#[test]
#[ignore = "needs sby, yosys and a solver (OSS CAD Suite)"]
fn real_failing_assertion_gives_located_diagnostic_and_trace() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("chip");
    new_project(&dir);
    enable_failing_assert(&dir);
    let ws = Workspace::open(&dir).unwrap();
    let opts = FormalOptions {
        modes: Some(vec![FormalMode::Bmc]),
        ..Default::default()
    };
    let rec = ws.formal_with(&opts, CancelToken::new(), &|_| {}).unwrap();
    assert!(!rec.ok, "{rec:#?}");
    assert_eq!(rec.diagnostics.len(), 1, "{:#?}", rec.diagnostics);
    let d = &rec.diagnostics[0];
    let src = std::fs::read_to_string(dir.join("rtl/counter.v")).unwrap();
    let want = src
        .lines()
        .position(|l| l.trim() == "assert (count != 5);")
        .unwrap()
        + 1;
    assert_eq!(d.line, Some(want as u32));
    assert!(d.file.as_ref().unwrap().ends_with("rtl/counter.v"));
    let vcd = rec
        .artifacts
        .iter()
        .find(|a| a.extension().is_some_and(|e| e == "vcd"));
    assert!(vcd.is_some_and(|p| p.is_file()), "{:#?}", rec.artifacts);
}

#[test]
#[ignore = "needs sby, yosys and a solver (OSS CAD Suite)"]
fn real_concurrent_sva_is_explained() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("chip");
    new_project(&dir);
    std::fs::write(
        dir.join("rtl/counter.v"),
        "module counter(input clk, input rst, input en, output reg [7:0] count);\n\
         always @(posedge clk) count <= rst ? 8'd0 : count + en;\n\
         assert property (@(posedge clk) rst |-> ##1 count == 0);\n\
         endmodule\n",
    )
    .unwrap();
    let ws = Workspace::open(&dir).unwrap();
    let opts = FormalOptions {
        modes: Some(vec![FormalMode::Bmc]),
        ..Default::default()
    };
    let rec = ws.formal_with(&opts, CancelToken::new(), &|_| {}).unwrap();
    assert!(!rec.ok);
    let d = &rec.diagnostics[0];
    assert_eq!(d.line, Some(3));
    assert!(d.message.contains("concurrent SVA"), "{}", d.message);
}
