//! Tests for the tools added by 1D: `run_tests`, `run_formal`, `check_equivalence`,
//! `list_signals`, `read_waveform`, `read_coverage`, and `simulate`'s `coverage` input.
//!
//! Fixtures (in `../fixtures/`) are copies of real tool output from the owning crates:
//! cocotb's `results.xml`, a Verilator lcov file, SBY logs, and a VCD/FST written by Icarus.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use indie_exec::NativeBackend;
use indie_tools::{cocotb, coverage};
use serde_json::{Value, json};

use super::{call, empty_toolchain, offline, snapshot, workspace, write};
use crate::toolhost::IndieToolHost;
use crate::{Toolchain, Workspace};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/toolhost/fixtures");

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(FIXTURES).join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn fixture_text(name: &str) -> String {
    String::from_utf8(fixture(name)).unwrap()
}

fn put_bytes(root: &Path, rel: &str, bytes: &[u8]) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

/// A minimal `run.json` for `runs/<op>/<id>/`, so `locate_run` finds it.
fn run_json(root: &Path, op: &str, id: &str, extra: Value) -> PathBuf {
    let dir = root.join("runs").join(op).join(id);
    let mut record = json!({
        "op": op, "ok": true, "summary": "fixture run", "run_dir": dir.to_string_lossy(),
        "started": "2026-01-01T00:00:00+00:00", "duration_ms": 1,
        "commands": [], "diagnostics": [], "metrics": {}, "artifacts": [],
    });
    for (k, v) in extra.as_object().unwrap() {
        record[k] = v.clone();
    }
    write(&dir, "run.json", &record.to_string());
    write(dir.parent().unwrap(), "latest", id);
    dir
}

fn text(r: &indie_toolhost::ToolResult) -> &str {
    &r.content
}

// ---- input validation ----

#[test]
fn new_tools_reject_bad_input() {
    let (_t, ws) = offline();
    let host = IndieToolHost::new(&ws);
    let cases = [
        ("run_tests", json!({"names": "all"})),
        ("run_tests", json!({"names": [""]})),
        ("run_tests", json!({"names": [5]})),
        ("run_tests", json!({"names": ["a\nb"]})),
        ("run_tests", json!({"seed": -1})),
        ("run_tests", json!({"seed": "x"})),
        ("run_formal", json!({"modes": []})),
        ("run_formal", json!({"modes": ["induct"]})),
        ("run_formal", json!({"modes": "bmc"})),
        ("run_formal", json!({"depth": 0})),
        ("run_formal", json!({"depth": 10_001})),
        ("run_formal", json!({"engine": "smtbmc; rm -rf /"})),
        ("run_formal", json!({"engine": ""})),
        ("check_equivalence", json!({"gate": "x.v"})),
        ("list_signals", json!({"limit": 0})),
        ("list_signals", json!({"limit": 501})),
        ("list_signals", json!({"filter": 3})),
        ("list_signals", json!({"op": "../x"})),
        ("list_signals", json!({"path": "a.vcd", "op": "sim"})),
        ("read_waveform", json!({})),
        ("read_waveform", json!({"signals": []})),
        ("read_waveform", json!({"signals": "count"})),
        ("read_waveform", json!({"signals": [""]})),
        ("read_waveform", json!({"signals": ["a"], "max_rows": 0})),
        ("read_waveform", json!({"signals": ["a"], "max_rows": 201})),
        ("read_waveform", json!({"signals": ["a"], "radix": "octal"})),
        ("read_coverage", json!({"max_lines": 0})),
        ("read_coverage", json!({"run_id": "a/b"})),
        ("simulate", json!({"coverage": "yes"})),
    ];
    for (name, input) in cases {
        let r = call(&host, name, input.clone());
        assert!(r.is_error, "{name} {input} should be rejected: {r:?}");
    }
    let too_many: Vec<String> = (0..33).map(|i| format!("s{i}")).collect();
    let r = call(&host, "read_waveform", json!({"signals": too_many}));
    assert!(r.is_error && r.content.contains("1 to 32"), "{}", r.content);
    let many_names: Vec<String> = (0..51).map(|i| format!("t{i}")).collect();
    let r = call(&host, "run_tests", json!({"names": many_names}));
    assert!(
        r.is_error && r.content.contains("at most 50"),
        "{}",
        r.content
    );
}

#[test]
fn run_tools_report_missing_configuration_or_tools_as_tool_errors() {
    let (_t, ws) = offline();
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "run_tests", json!({}));
    assert!(
        r.is_error && r.content.contains("no [test] section"),
        "{}",
        r.content
    );
    let r = call(&host, "run_formal", json!({}));
    assert!(r.is_error && r.content.contains("sby"), "{}", r.content);
    let r = call(
        &host,
        "run_formal",
        json!({"modes": ["bmc", "cover"], "depth": 5, "engine": "smtbmc z3"}),
    );
    assert!(r.is_error && r.content.contains("sby"), "{}", r.content);
    let r = call(&host, "check_equivalence", json!({}));
    assert!(r.is_error && r.content.contains("eqy"), "{}", r.content);
    let r = call(&host, "simulate", json!({"coverage": true}));
    assert!(r.is_error, "{}", r.content);
    assert!(
        !ws.project.runs_dir().exists(),
        "a tool that could not run left a run directory"
    );
}

#[test]
fn undeclared_neighbours_of_the_new_tools_are_still_refused() {
    let (_t, ws) = offline();
    let host = IndieToolHost::new(&ws);
    for name in ["run_cocotb", "run_sby", "read_vcd", "run_equiv", "coverage"] {
        let r = call(&host, name, json!({}));
        assert!(r.is_error && r.content.contains("refused"), "{name}: {r:?}");
    }
}

// ---- run_tests output shaping, from a record shaped like a real failed cocotb run ----

/// `runs/test/<id>/` as `Workspace::test` leaves it for the mixed cocotb results fixture.
fn fake_test_run(ws: &Workspace, with_wave: bool) -> PathBuf {
    let root = ws.project.root();
    let xml = fixture_text("cocotb_results_mixed.xml");
    let results = cocotb::parse_results(&xml, &|p| PathBuf::from(p)).unwrap();
    let counts = cocotb::count(&results);
    let dir = root.join("runs/test/20260101-000000");
    let mut artifacts = vec![dir.join("results.xml").to_string_lossy().into_owned()];
    write(&dir, "results.xml", &xml);
    if with_wave {
        put_bytes(&dir, "sim_build/counter.fst", &fixture("counter.fst"));
        artifacts.push(
            dir.join("sim_build/counter.fst")
                .to_string_lossy()
                .into_owned(),
        );
    }
    write(&dir, "log.txt", "cocotb log line\n");
    run_json(
        root,
        "test",
        "20260101-000000",
        json!({
            "ok": false,
            "summary": "FAIL: 3 of 9 test(s) failed",
            "diagnostics": cocotb::diagnostics(&results),
            "artifacts": artifacts,
            "metrics": {"tests": results, "counts": counts, "seed": 1795698642u64, "simulator": "icarus"},
        }),
    )
}

#[test]
fn read_run_shows_per_test_results_failures_first_with_location_and_sim_time() {
    let (_t, ws) = offline();
    fake_test_run(&ws, true);
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "read_run", json!({"op": "test"}));
    assert!(!r.is_error, "{}", r.content);
    let t = text(&r);
    assert!(t.contains("[FAILED]"), "{t}");
    assert!(
        t.contains("tests: 9 total, 5 passed, 3 failed, 0 errors, 1 skipped")
            || t.contains("tests: 9 total"),
        "{t}"
    );
    assert!(t.contains("seed 1795698642"), "{t}");
    // The failing test: qualified name, file:line from the traceback, stop time and message.
    assert!(t.contains("FAIL test_counter.reset_and_count"), "{t}");
    assert!(t.contains("test_counter.py:15"), "{t}");
    assert!(t.contains("failed at sim time 70ns"), "{t}");
    assert!(t.contains("count 00000101"), "{t}");
    // Failures are listed before passes.
    let fail = t.find("FAIL test_counter.reset_and_count").unwrap();
    let pass = t.find("PASS test_mix.passes").unwrap();
    assert!(fail < pass, "{t}");
    assert!(t.contains("SKIP test_mix.skipped"), "{t}");
    // The per-failure diagnostics are not repeated below the table.
    assert!(!t.contains("diagnostics:"), "{t}");
    assert!(
        t.contains("waveform: runs/test/20260101-000000/sim_build/counter.fst"),
        "{t}"
    );
    // The full record is still in `data`.
    assert_eq!(r.data.as_ref().unwrap()["op"], "test");
}

#[test]
fn a_failed_test_run_without_a_waveform_says_how_to_get_one() {
    let (_t, ws) = offline();
    fake_test_run(&ws, false);
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "read_run", json!({"op": "test"}));
    assert!(text(&r).contains("waves = true"), "{}", r.content);
}

#[test]
fn a_test_run_that_never_ran_tests_shows_its_diagnostics() {
    let (_t, ws) = offline();
    let root = ws.project.root().to_path_buf();
    run_json(
        &root,
        "test",
        "20260101-000000",
        json!({
            "ok": false, "summary": "build failed (1 problem(s))",
            "diagnostics": [{"severity": "error", "tool": "iverilog",
                "file": root.join("rtl/counter.v").to_string_lossy(), "line": 7, "column": 1,
                "message": "syntax error"}],
            "metrics": {"simulator": "icarus"},
        }),
    );
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "read_run", json!({"op": "test"}));
    let t = text(&r);
    assert!(t.contains("rtl/counter.v:7:1"), "{t}");
    assert!(t.contains("syntax error"), "{t}");
}

#[test]
fn many_tests_are_capped_with_a_marker() {
    let (_t, ws) = offline();
    let tests: Vec<Value> = (0..45)
        .map(|i| {
            json!({"module": "test_big", "name": format!("t{i}"),
                   "status": if i == 3 { "fail" } else { "pass" }, "duration_s": 0.0,
                   "message": "a\nb\nc\nd\ne\nf"})
        })
        .collect();
    run_json(
        ws.project.root(),
        "test",
        "20260101-000000",
        json!({"ok": false, "summary": "FAIL", "metrics": {"tests": tests}}),
    );
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "read_run", json!({"op": "test"}));
    let t = text(&r);
    assert!(t.contains("tests: 45 total, 44 passed, 1 failed"), "{t}");
    assert!(t.contains("[truncated: 15 more lines]"), "{t}");
    // Messages are cut to four lines, with a marker.
    assert!(t.contains("[truncated: 2 more lines]"), "{t}");
    assert!(t.find("FAIL test_big.t3").unwrap() < t.find("PASS test_big.t0").unwrap());
}

// ---- run_formal with a fake sby that replays real logs ----

fn fake_sby(bin: &Path) {
    std::fs::create_dir_all(bin).unwrap();
    for (task, fixture) in [
        ("bmc", "sby_fail_bmc.txt"),
        ("prove", "sby_pass_prove.txt"),
        ("cover", "sby_pass_cover.txt"),
    ] {
        std::fs::write(bin.join(format!("out_{task}.txt")), fixture_text(fixture)).unwrap();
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

fn formal_workspace(tmp: &Path) -> Workspace {
    let dir = tmp.join("chip");
    indie_project::templates::create(&dir, "chip", "counter_formal").unwrap();
    let bin = tmp.join("bin");
    fake_sby(&bin);
    let toolchain = Toolchain::new(
        Arc::new(NativeBackend::with_search_dirs(vec![bin])),
        None,
        Default::default(),
    );
    Workspace::with_toolchain(indie_project::Project::load(&dir).unwrap(), toolchain)
}

#[test]
fn run_formal_reports_failing_assertion_location_step_and_trace() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = formal_workspace(tmp.path());
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "run_formal", json!({}));
    assert!(
        !r.is_error,
        "a failing assertion is a normal result: {}",
        r.content
    );
    let t = text(&r);
    assert!(t.contains("[FAILED]"), "{t}");
    assert!(t.contains("bmc: FAIL"), "{t}");
    assert!(t.contains("rtl/counter.v:44:9"), "{t}");
    assert!(t.contains("step 6"), "{t}");
    assert!(t.contains("tasks:\n  bmc: FAIL"), "{t}");
    assert!(
        t.contains("prove: PASS") || t.contains("prove: proved by induction"),
        "{t}"
    );
    assert!(t.contains("1 failing"), "{t}");
    // The counterexample trace is named as a project-relative path.
    assert!(
        t.contains("/formal_bmc/engine_0/trace.vcd") && t.contains("runs/formal/"),
        "{t}"
    );
    assert!(
        !t.contains(&tmp.path().to_string_lossy().to_string()),
        "absolute paths leaked: {t}"
    );
    assert_eq!(r.data.unwrap()["ok"], false);
}

#[test]
fn run_formal_modes_override_runs_only_those_tasks() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = formal_workspace(tmp.path());
    let host = IndieToolHost::new(&ws);
    let r = call(
        &host,
        "run_formal",
        json!({"modes": ["prove", "cover"], "depth": 8}),
    );
    assert!(!r.is_error, "{}", r.content);
    let t = text(&r);
    assert!(t.contains("[ok]"), "{t}");
    assert!(!t.contains("bmc:"), "{t}");
    let sby = std::fs::read_to_string(
        std::fs::read_dir(ws.project.root().join("runs/formal"))
            .unwrap()
            .flatten()
            .find(|e| e.path().is_dir())
            .unwrap()
            .path()
            .join("formal.sby"),
    )
    .unwrap();
    assert!(sby.contains("[tasks]\nprove\ncover\n"), "{sby}");
    assert!(sby.contains("depth 8"), "{sby}");
}

#[test]
fn a_formal_trace_that_is_not_a_waveform_is_a_tool_error_not_a_crash() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = formal_workspace(tmp.path());
    let host = IndieToolHost::new(&ws);
    call(&host, "run_formal", json!({}));
    // The fake sby writes the word "trace" into trace.vcd.
    let r = call(&host, "list_signals", json!({"op": "formal"}));
    assert!(r.is_error, "{}", r.content);
    assert!(r.content.contains("trace.vcd"), "{}", r.content);
}

// ---- check_equivalence output shaping, from records built with the real EQY parser ----

/// `runs/equiv/<id>/` as `Workspace::equiv` records it for a real EQY log.
fn fake_equiv_run(ws: &Workspace, log: &str) {
    let root = ws.project.root();
    let result = indie_tools::eqy::parse_log(&fixture_text(log));
    let failed = result
        .partitions
        .iter()
        .any(|p| p.status == indie_tools::eqy::PartitionStatus::Failed);
    let diagnostics: Vec<Value> = result
        .partitions
        .iter()
        .filter(|p| p.status == indie_tools::eqy::PartitionStatus::Failed)
        .map(|p| {
            json!({"severity": "error", "tool": "eqy", "code": p.name,
                   "message": format!("partition '{}' is not equivalent between RTL and netlist (counterexample: runs/equiv/20260101-000000/work/trace.vcd)", p.name)})
        })
        .collect();
    run_json(
        root,
        "equiv",
        "20260101-000000",
        json!({
            "ok": !failed,
            "summary": if failed { "NOT EQUIVALENT (1/1 partitions differ: counter.count)" } else { "EQUIVALENT (1/1 partitions proven, strategy sby)" },
            "diagnostics": diagnostics,
            "metrics": {"gate": "runs/synth/x/netlist.v", "strategy": "sby",
                        "verdict": result.verdict, "partitions": result.partitions},
        }),
    );
}

#[test]
fn equivalence_failure_lists_the_differing_partition_and_counterexample() {
    let (_t, ws) = offline();
    fake_equiv_run(&ws, "eqy_fail.txt");
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "read_run", json!({"op": "equiv"}));
    let t = text(&r);
    assert!(
        t.contains("[FAILED]") && t.contains("NOT EQUIVALENT"),
        "{t}"
    );
    assert!(
        t.contains("equivalence: FAIL (strategy sby, gate runs/synth/x/netlist.v)"),
        "{t}"
    );
    assert!(
        t.contains("partitions (1):\n  counter.count: failed (sby)"),
        "{t}"
    );
    assert!(t.contains("counterexample: runs/equiv/"), "{t}");
}

#[test]
fn equivalence_pass_is_short() {
    let (_t, ws) = offline();
    fake_equiv_run(&ws, "eqy_pass.txt");
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "read_run", json!({"op": "equiv"}));
    let t = text(&r);
    assert!(t.contains("[ok]") && t.contains("EQUIVALENT"), "{t}");
    assert!(t.contains("equivalence: PASS"), "{t}");
    assert!(t.contains("counter.count: proven"), "{t}");
}

// ---- waveform tools ----

/// A project with a sim run holding the counter VCD, plus the same files under `waves/`.
fn wave_project() -> (tempfile::TempDir, Workspace) {
    let (t, ws) = offline();
    let root = ws.project.root().to_path_buf();
    let dir = run_json(&root, "sim", "20260101-000000", json!({}));
    put_bytes(&dir, "waves.vcd", &fixture("counter.vcd"));
    put_bytes(&root, "waves/counter.fst", &fixture("counter.fst"));
    put_bytes(&root, "waves/counter.vcd", &fixture("counter.vcd"));
    (t, ws)
}

#[test]
fn list_signals_describes_the_file_and_filters() {
    let (_t, ws) = wave_project();
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "list_signals", json!({}));
    assert!(!r.is_error, "{}", r.content);
    let t = text(&r);
    assert!(
        t.contains("waveform: runs/sim/20260101-000000/waves.vcd (VCD, timescale 1ps"),
        "{t}"
    );
    assert!(t.contains("changes from"), "{t}");
    assert!(t.contains("tb_counter.count [7:0]"), "{t}");
    assert!(t.contains("tb_counter.dut.count"), "{t}");
    let d = r.data.unwrap();
    assert_eq!(d["signal_count"], 11);

    let r = call(&host, "list_signals", json!({"filter": "dut.cou"}));
    let t = text(&r);
    assert!(t.contains("signals matching 'dut.cou': 1 of 11"), "{t}");
    assert!(!t.contains("tb_counter.errors"), "{t}");
    let r = call(&host, "list_signals", json!({"filter": "*.count"}));
    assert_eq!(r.data.unwrap()["matched"], 2);
    let r = call(
        &host,
        "list_signals",
        json!({"filter": "nothing_like_this"}),
    );
    assert!(!r.is_error && text(&r).contains("(none"), "{}", r.content);
}

#[test]
fn list_signals_is_capped_and_says_so() {
    let (_t, ws) = wave_project();
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "list_signals", json!({"limit": 3}));
    let t = text(&r);
    assert!(t.contains("[truncated: 8 more lines]"), "{t}");
    assert_eq!(r.data.unwrap()["signals"].as_array().unwrap().len(), 3);
}

#[test]
fn list_signals_reads_fst_by_path_and_by_run_with_other_files_named() {
    let (_t, ws) = wave_project();
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "list_signals", json!({"path": "waves/counter.fst"}));
    assert!(!r.is_error, "{}", r.content);
    assert!(text(&r).contains("(FST"), "{}", r.content);

    // Two waveforms in one run: the conventional name wins and the other is named.
    let dir = ws.project.root().join("runs/sim/20260101-000000");
    put_bytes(&dir, "extra/other.fst", &fixture("counter.fst"));
    let r = call(&host, "list_signals", json!({"run_id": "20260101-000000"}));
    let t = text(&r);
    assert!(t.contains("waves.vcd"), "{t}");
    assert!(
        t.contains("other waveforms in this run (pass one as `path`): runs/sim/20260101-000000/extra/other.fst"),
        "{t}"
    );
}

#[test]
fn read_waveform_shows_a_window_of_changes() {
    let (_t, ws) = wave_project();
    let host = IndieToolHost::new(&ws);
    let r = call(
        &host,
        "read_waveform",
        json!({"signals": ["tb_counter.count", "tb_counter.en"], "from": "14ns", "to": "36ns", "radix": "dec"}),
    );
    assert!(!r.is_error, "{}", r.content);
    let t = text(&r);
    assert!(
        t.starts_with("waveform: runs/sim/20260101-000000/waves.vcd"),
        "{t}"
    );
    assert!(
        t.contains("tb_counter.count") && t.contains("tb_counter.en"),
        "{t}"
    );
    // count goes 1 -> 2 -> 3 inside the window (at 15, 25 and 35 ns).
    assert!(t.contains("15ns"), "{t}");
    assert!(t.contains("35ns"), "{t}");
    assert!(
        !t.lines()
            .any(|l| l.starts_with("5ns") || l.starts_with("6ns")),
        "outside the window: {t}"
    );
    let d = r.data.unwrap();
    assert_eq!(d["from_fs"], 14_000_000u64);
    assert_eq!(d["to_fs"], 36_000_000u64);
}

#[test]
fn read_waveform_accepts_wildcards_and_caps_rows() {
    let (_t, ws) = wave_project();
    let host = IndieToolHost::new(&ws);
    let r = call(
        &host,
        "read_waveform",
        json!({"path": "waves/counter.vcd", "signals": ["tb_counter.clk"], "max_rows": 3}),
    );
    assert!(!r.is_error, "{}", r.content);
    let t = text(&r).to_ascii_lowercase();
    assert!(t.contains("truncated"), "{t}");
    let r = call(
        &host,
        "read_waveform",
        json!({"signals": ["*.count"], "from": "0", "to": "6ns"}),
    );
    assert!(!r.is_error, "{}", r.content);
    assert!(text(&r).contains("2 signal(s)"), "{}", r.content);
}

#[test]
fn read_waveform_reports_bad_names_and_times_clearly() {
    let (_t, ws) = wave_project();
    let host = IndieToolHost::new(&ws);
    let r = call(
        &host,
        "read_waveform",
        json!({"signals": ["tb_counter.cnt"]}),
    );
    assert!(
        r.is_error && r.content.contains("no signal named"),
        "{}",
        r.content
    );
    let r = call(&host, "read_waveform", json!({"signals": ["count"]}));
    assert!(
        r.is_error && r.content.contains("did you mean"),
        "{}",
        r.content
    );
    let r = call(
        &host,
        "read_waveform",
        json!({"signals": ["tb_counter.count"], "from": "soon"}),
    );
    assert!(r.is_error && r.content.contains("`from`"), "{}", r.content);
    let r = call(
        &host,
        "read_waveform",
        json!({"signals": ["tb_counter.count"], "from": "30ns", "to": "10ns"}),
    );
    assert!(
        r.is_error && r.content.contains("after `to`"),
        "{}",
        r.content
    );
}

#[test]
fn waveform_paths_are_contained_and_typed() {
    let (_t, ws) = wave_project();
    let root = ws.project.root().to_path_buf();
    write(&root, "notes.txt", "hello");
    put_bytes(&root, ".git/hidden.vcd", &fixture("counter.vcd"));
    let host = IndieToolHost::new(&ws);
    for path in [
        "../escape.vcd",
        "/etc/shadow.vcd",
        "C:/Windows/x.vcd",
        ".git/hidden.vcd",
        ".env.vcd/../.env",
    ] {
        for tool in ["list_signals", "read_waveform"] {
            let r = call(&host, tool, json!({"path": path, "signals": ["x"]}));
            assert!(r.is_error, "{tool} {path}: {}", r.content);
        }
    }
    let r = call(&host, "list_signals", json!({"path": "notes.txt"}));
    assert!(
        r.is_error && r.content.contains("not a waveform"),
        "{}",
        r.content
    );
    let r = call(&host, "list_signals", json!({"path": "waves/missing.vcd"}));
    assert!(
        r.is_error && r.content.contains("no such waveform"),
        "{}",
        r.content
    );
    let r = call(&host, "list_signals", json!({"path": "waves"}));
    assert!(r.is_error, "{}", r.content);
    let r = call(
        &host,
        "list_signals",
        json!({"op": "sim", "path": "waves/counter.vcd"}),
    );
    assert!(
        r.is_error && r.content.contains("not both"),
        "{}",
        r.content
    );
}

#[test]
fn waveform_tools_explain_missing_runs_and_files() {
    let (_t, ws) = offline();
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "list_signals", json!({}));
    assert!(
        r.is_error && r.content.contains("no 'sim' runs"),
        "{}",
        r.content
    );
    run_json(ws.project.root(), "sim", "20260101-000000", json!({}));
    let r = call(&host, "list_signals", json!({}));
    assert!(
        r.is_error && r.content.contains("no waveform") && r.content.contains("$dumpfile"),
        "{}",
        r.content
    );
    let r = call(&host, "list_signals", json!({"run_id": "nope"}));
    assert!(
        r.is_error && r.content.contains("Most recent ids"),
        "{}",
        r.content
    );
}

#[test]
fn a_waveform_read_does_not_change_the_project() {
    let (_t, ws) = wave_project();
    let host = IndieToolHost::new(&ws);
    let before = snapshot(ws.project.root());
    call(&host, "list_signals", json!({}));
    call(&host, "read_waveform", json!({"signals": ["*"]}));
    call(&host, "read_coverage", json!({}));
    assert_eq!(snapshot(ws.project.root()), before);
}

// ---- read_coverage ----

/// `runs/sim/<id>/coverage.json` from the real Verilator lcov fixture, with the fixture's
/// `/mnt/f/proj/` paths mapped into the test project (the testbench is dropped, as `sim` does).
fn coverage_project() -> (tempfile::TempDir, Workspace) {
    let (t, ws) = offline();
    let root = ws.project.root().to_path_buf();
    let to_host = |p: &str| match p.strip_prefix("/mnt/f/proj/") {
        Some(rel) => root.join(rel),
        None => PathBuf::from(p),
    };
    let mut cov = coverage::parse_lcov(&fixture_text("coverage_wsl.info"), &to_host);
    cov.remove_files(|p| p.ends_with("tb/tb_counter.v"));
    let dir = run_json(&root, "sim", "20260101-000000", json!({}));
    write(&dir, "coverage.json", &serde_json::to_string(&cov).unwrap());
    (t, ws)
}

#[test]
fn read_coverage_summarizes_files() {
    let (_t, ws) = coverage_project();
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "read_coverage", json!({}));
    assert!(!r.is_error, "{}", r.content);
    let t = text(&r);
    assert!(
        t.contains("coverage of runs/sim/20260101-000000: 88.9%"),
        "{t}"
    );
    assert!(t.contains("rtl/counter.v  88.9%  8/9"), "{t}");
    assert!(!t.contains("tb_counter"), "{t}");
    assert!(t.contains("Pass `file`"), "{t}");
    let d = r.data.unwrap();
    assert_eq!(d["files"][0]["path"], "rtl/counter.v");
    assert_eq!(d["lines_found"], 9);
}

#[test]
fn read_coverage_lists_uncovered_lines_with_source() {
    let (_t, ws) = coverage_project();
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "read_coverage", json!({"file": "rtl/counter.v"}));
    assert!(!r.is_error, "{}", r.content);
    let t = text(&r);
    assert!(
        t.contains("rtl/counter.v: 88.9% (8/9 instrumented lines hit)"),
        "{t}"
    );
    assert!(t.contains("uncovered lines (1): 9"), "{t}");
    let source = std::fs::read_to_string(ws.project.root().join("rtl/counter.v")).unwrap();
    let line9 = source.lines().nth(8).unwrap().trim_end();
    assert!(t.contains(&format!("    9 | {line9}")), "{t}");
    assert_eq!(r.data.unwrap()["uncovered_lines"], json!([9]));
}

#[test]
fn read_coverage_errors_say_what_to_do() {
    let (_t, ws) = coverage_project();
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "read_coverage", json!({"file": "rtl/other.v"}));
    assert!(
        r.is_error && r.content.contains("Files with coverage: rtl/counter.v"),
        "{}",
        r.content
    );
    for path in ["../x.v", "/abs/x.v", ".git/config", ".env"] {
        let r = call(&host, "read_coverage", json!({"file": path}));
        assert!(r.is_error, "{path}: {}", r.content);
    }
    // A sim run recorded without coverage.
    let root = ws.project.root().to_path_buf();
    run_json(&root, "sim", "20260102-000000", json!({}));
    let r = call(&host, "read_coverage", json!({}));
    assert!(
        r.is_error && r.content.contains("simulate") && r.content.contains("coverage=true"),
        "{}",
        r.content
    );
    // The older run is still readable by id.
    let r = call(&host, "read_coverage", json!({"run_id": "20260101-000000"}));
    assert!(!r.is_error, "{}", r.content);
    let r = call(&host, "read_coverage", json!({"op": "lint"}));
    assert!(
        r.is_error && r.content.contains("no 'lint' runs"),
        "{}",
        r.content
    );
}

#[test]
fn project_info_reports_the_checks_and_their_tools() {
    let (_t, ws) = offline();
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "project_info", json!({}));
    let t = text(&r);
    assert!(t.contains("tests not configured"), "{t}");
    assert!(
        t.contains("sby: not found") && t.contains("eqy: not found"),
        "{t}"
    );
    let d = r.data.unwrap();
    assert_eq!(d["checks"]["test_configured"], false);
    assert_eq!(d["backends"]["sby"]["found"], false);
}

#[test]
fn an_empty_toolchain_is_what_these_tests_assume() {
    // Guards the premise of the offline tests above: nothing is installed.
    let tc = empty_toolchain();
    for tool in ["sby", "eqy", "iverilog"] {
        assert!(tc.resolve(tool).is_err(), "{tool} unexpectedly found");
    }
    let _ = workspace; // keep the shared helper referenced
}

// ---- tests that need real tools: `cargo test -p indie-core -- --ignored` ----

/// A counter project with cocotb tests whose RTL has a seeded off-by-one: `count + 2'd2`.
/// Needs Icarus and a Python with cocotb (`INDIE_PYTHON`, or `[test] python`).
#[test]
#[ignore = "needs iverilog + vvp and INDIE_PYTHON pointing at a Python with cocotb"]
fn seeded_off_by_one_fails_run_tests_and_read_waveform_shows_the_wrong_value() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("p");
    indie_project::templates::create(&dir, "demo", "counter_cocotb").unwrap();
    // Record waveforms.
    let toml = std::fs::read_to_string(dir.join("indie.toml")).unwrap();
    std::fs::write(
        dir.join("indie.toml"),
        toml.replace(
            "simulator = \"icarus\"",
            "simulator = \"icarus\"\nwaves = true",
        ),
    )
    .unwrap();
    let ws = Workspace::with_toolchain(
        indie_project::Project::load(&dir).unwrap(),
        Toolchain::detect(Default::default()),
    );
    let host = IndieToolHost::new(&ws);

    // Clean design: everything passes.
    let r = call(&host, "run_tests", json!({}));
    assert!(!r.is_error, "{}", r.content);
    assert!(r.content.contains("[ok]"), "{}", r.content);
    assert_eq!(r.data.as_ref().unwrap()["ok"], true);

    // Seed the bug.
    let rtl = dir.join("rtl/counter.v");
    let src = std::fs::read_to_string(&rtl).unwrap();
    assert!(src.contains("count + 1'b1"));
    std::fs::write(&rtl, src.replace("count + 1'b1", "count + 2'd2")).unwrap();

    let r = call(&host, "run_tests", json!({}));
    assert!(
        !r.is_error,
        "a failing test is a normal result: {}",
        r.content
    );
    let t = r.content.clone();
    assert!(
        t.contains("[FAILED]") && t.contains("FAIL test_counter.counts_up_when_enabled"),
        "{t}"
    );
    assert!(t.contains("tests/test_counter.py:"), "{t}");
    assert_eq!(r.data.as_ref().unwrap()["ok"], false);
    // The failure time and a waveform are reported.
    let time = t
        .split("failed at sim time ")
        .nth(1)
        .and_then(|s| s.split_whitespace().next())
        .unwrap_or_else(|| panic!("no failure time in:\n{t}"))
        .trim_end_matches(',')
        .to_string();
    assert!(time.ends_with("ns"), "{time}");
    assert!(t.contains("waveform: runs/test/"), "{t}");

    // One test by name.
    let r = call(
        &host,
        "run_tests",
        json!({"names": ["reset_clears_count"], "seed": 7}),
    );
    assert!(!r.is_error, "{}", r.content);
    assert!(
        r.content.contains("PASS test_counter.reset_clears_count"),
        "{}",
        r.content
    );
    assert!(r.content.contains("seed 7"), "{}", r.content);
    assert!(
        !r.content.contains("counts_up_when_enabled"),
        "{}",
        r.content
    );

    // Re-run the failing test, then read the waveform around the failure.
    let r = call(
        &host,
        "run_tests",
        json!({"names": ["counts_up_when_enabled"]}),
    );
    let t = r.content.clone();
    let stop = t
        .split("failed at sim time ")
        .nth(1)
        .and_then(|s| s.split_whitespace().next())
        .unwrap()
        .trim_end_matches(',')
        .to_string();
    let signals = call(
        &host,
        "list_signals",
        json!({"op": "test", "filter": "*.count"}),
    );
    assert!(!signals.is_error, "{}", signals.content);
    assert!(
        signals.content.contains("counter.count"),
        "{}",
        signals.content
    );
    let name = signals.data.unwrap()["signals"][0]["name"]
        .as_str()
        .unwrap()
        .to_string();
    let r = call(
        &host,
        "read_waveform",
        json!({"op": "test", "signals": [name], "to": stop, "radix": "dec"}),
    );
    assert!(!r.is_error, "{}", r.content);
    // The first count after reset is 2 (the seeded bug), where the test expects 1.
    let rows: Vec<&str> = r.content.lines().filter(|l| l.contains("ns")).collect();
    assert!(
        rows.iter()
            .any(|l| l.split_whitespace().last() == Some("2")),
        "no row with count = 2:\n{}",
        r.content
    );
}

/// Coverage through the tool layer: `simulate` with `coverage: true` (Verilator), then
/// `read_coverage`.
#[test]
#[ignore = "needs verilator (WSL is fine) and takes about a minute"]
fn simulate_with_coverage_then_read_coverage() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("p");
    indie_project::templates::create(&dir, "demo", "counter").unwrap();
    let toml = std::fs::read_to_string(dir.join("indie.toml")).unwrap();
    assert!(toml.contains("simulator = \"icarus\""), "{toml}");
    std::fs::write(
        dir.join("indie.toml"),
        toml.replace("simulator = \"icarus\"", "simulator = \"verilator\""),
    )
    .unwrap();
    let ws = Workspace::with_toolchain(
        indie_project::Project::load(&dir).unwrap(),
        Toolchain::detect(Default::default()),
    );
    let host = IndieToolHost::new(&ws);
    let r = call(&host, "simulate", json!({"coverage": true}));
    assert!(!r.is_error, "{}", r.content);
    assert!(r.content.contains("coverage: "), "{}", r.content);
    let r = call(&host, "read_coverage", json!({}));
    assert!(!r.is_error, "{}", r.content);
    assert!(r.content.contains("rtl/counter.v"), "{}", r.content);
    let r = call(&host, "read_coverage", json!({"file": "rtl/counter.v"}));
    assert!(!r.is_error, "{}", r.content);
}
