//! `Workspace::hierarchy` against real slang (`cargo test -p indie-core --test hierarchy -- --ignored`).
//! Needs `slang` (PATH, `INDIE_TOOL_PATH` or `INDIE_OSS_CAD_SUITE`); the VCD cross-check also
//! needs Icarus.

use std::path::Path;
use std::sync::Arc;

use indie_core::hierarchy::{FindQuery, HierarchyOptions};
use indie_core::{CancelToken, Project, Toolchain, Workspace};
use indie_project::templates;

fn fixture_rtl() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hier/rtl")
}

/// A project whose design is the 3-level fixture (two instances of `leaf` under `mid`).
fn three_level_project(dir: &Path, toolchain: Toolchain) -> Workspace {
    std::fs::create_dir_all(dir.join("rtl")).unwrap();
    for f in ["leaf.v", "mid.v", "top.v"] {
        std::fs::copy(fixture_rtl().join(f), dir.join("rtl").join(f)).unwrap();
    }
    std::fs::write(
        dir.join("indie.toml"),
        "[project]\nname = \"h3\"\ntop = \"top\"\n\n[sources]\nrtl = [\"rtl/*.v\"]\n",
    )
    .unwrap();
    Workspace::with_toolchain(Project::load(dir).unwrap(), toolchain)
}

fn no_tools() -> Toolchain {
    Toolchain::new(
        Arc::new(indie_exec::NativeBackend::with_search_dirs(vec![])),
        None,
        Default::default(),
    )
}

#[test]
fn missing_slang_is_a_clear_error_and_leaves_no_run_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = three_level_project(&tmp.path().join("p"), no_tools());
    let err = ws
        .hierarchy(&HierarchyOptions::default(), CancelToken::new(), &|_| {})
        .unwrap_err();
    assert!(err.to_string().contains("slang"), "{err}");
    assert!(!ws.project.runs_dir().exists());
    assert!(ws.latest_hierarchy().is_none());
}

#[test]
#[ignore = "needs slang"]
fn three_levels_with_two_instances_of_one_module() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = three_level_project(&tmp.path().join("p"), Toolchain::detect(Default::default()));
    let r = ws
        .hierarchy(&HierarchyOptions::default(), CancelToken::new(), &|_| {})
        .unwrap();
    assert!(r.ok, "{r:#?}");
    assert!(r.run_dir.join("hierarchy.json").is_file());
    assert!(
        !r.run_dir.join("ast.json").exists(),
        "the large dump is deleted"
    );
    assert_eq!(r.metrics["instances"], 4);

    let loaded = ws.latest_hierarchy().unwrap();
    assert!(!loaded.stale);
    assert!(loaded.newer_failure.is_none());
    let i = &loaded.index;
    let paths: Vec<_> = i.instances.iter().map(|x| x.path.as_str()).collect();
    assert_eq!(
        paths,
        ["top", "top.u_mid", "top.u_mid.u_a", "top.u_mid.u_b"]
    );

    // The cursor is in leaf.v: both instances are candidates.
    let r = i.find(&FindQuery {
        name: "q",
        file: Some("rtl/leaf.v"),
        line: Some(10),
    });
    let hits: Vec<_> = r.hits.iter().map(|h| h.path.as_str()).collect();
    assert_eq!(hits, ["top.u_mid.u_a.q", "top.u_mid.u_b.q"]);
    assert_eq!(r.hits[0].decl.file, "rtl/leaf.v");

    // Drivers cross the port: u_a.q feeds mid's `a`.
    let c = i
        .connections("top.u_mid.a", Some(ws.project.root()))
        .unwrap();
    assert_eq!(c.drivers[0].via.as_deref(), Some("top.u_mid.u_a.q"));
    assert_eq!(c.loads[0].text.as_deref(), Some("assign sum = a ^ b;"));

    // Editing a source makes the index stale.
    std::thread::sleep(std::time::Duration::from_millis(50));
    std::fs::write(ws.project.root().join("rtl/top.v"), "// edited\nmodule top(input clk, input en, output [3:0] result);\n mid u_mid(.clk(clk), .en(en), .sum(result));\nendmodule\n").unwrap();
    assert!(ws.latest_hierarchy().unwrap().stale);
}

#[test]
#[ignore = "needs slang"]
fn a_timescale_in_some_files_only_still_elaborates() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("p");
    let ws = three_level_project(&dir, Toolchain::detect(Default::default()));
    let top = std::fs::read_to_string(dir.join("rtl/top.v")).unwrap();
    std::fs::write(dir.join("rtl/top.v"), format!("`timescale 1ns/1ps\n{top}")).unwrap();
    let r = ws
        .hierarchy(&HierarchyOptions::default(), CancelToken::new(), &|_| {})
        .unwrap();
    assert!(r.ok, "{r:#?}");
}

#[test]
#[ignore = "needs slang"]
fn an_error_in_the_design_keeps_the_last_good_index_available() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = three_level_project(&tmp.path().join("p"), Toolchain::detect(Default::default()));
    let good = ws
        .hierarchy(&HierarchyOptions::default(), CancelToken::new(), &|_| {})
        .unwrap();
    assert!(good.ok, "{good:#?}");
    std::thread::sleep(std::time::Duration::from_millis(1100));

    let leaf = ws.project.root().join("rtl/leaf.v");
    let text = std::fs::read_to_string(&leaf).unwrap();
    std::fs::write(&leaf, text.replace("q <= next;", "q <= nxt;")).unwrap();
    let bad = ws
        .hierarchy(&HierarchyOptions::default(), CancelToken::new(), &|_| {})
        .unwrap();
    assert!(!bad.ok);
    let d = bad
        .diagnostics
        .iter()
        .find(|d| d.message.contains("nxt"))
        .expect("slang's error is a diagnostic");
    assert_eq!(d.line, Some(10));
    assert_eq!(d.tool, "slang");

    let loaded = ws.latest_hierarchy().unwrap();
    assert_eq!(loaded.run_dir, good.run_dir, "falls back to the good run");
    assert!(loaded.newer_failure.is_some());
}

#[test]
#[ignore = "needs slang and iverilog"]
fn index_paths_match_the_names_in_a_real_waveform() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("p");
    templates::create(&dir, "demo", "counter").unwrap();
    let ws = Workspace::with_toolchain(
        Project::load(&dir).unwrap(),
        Toolchain::detect(Default::default()),
    );
    let sim = ws.sim(CancelToken::new(), &|_| {}).unwrap();
    assert!(sim.ok, "{sim:#?}");
    let h = ws
        .hierarchy(&HierarchyOptions::default(), CancelToken::new(), &|_| {})
        .unwrap();
    assert!(h.ok, "{h:#?}");
    let index = ws.latest_hierarchy().unwrap().index;

    let vcd = sim
        .artifacts
        .iter()
        .find(|a| a.extension().is_some_and(|e| e == "vcd"))
        .expect("the testbench dumps a VCD");
    let wave = indie_wave::Waveform::open(vcd).unwrap();
    let names: Vec<String> = wave
        .signals(None)
        .into_iter()
        .map(|s| s.name)
        .filter(|n| !n.ends_with(".WIDTH"))
        .collect();
    assert!(
        names.iter().any(|n| n == "tb_counter.dut.count"),
        "{names:?}"
    );
    // Every signal Icarus dumped is a signal of the index at exactly that path.
    for n in &names {
        assert!(
            index.signal(n).is_some(),
            "waveform signal {n} is not in the index ({} instances)",
            index.instances.len()
        );
    }
    // And the editor side: `count` in rtl/counter.v is the one under `dut`.
    let hits = index.find(&FindQuery {
        name: "count",
        file: Some("rtl/counter.v"),
        line: Some(15),
    });
    assert_eq!(hits.hits.len(), 1);
    assert_eq!(hits.hits[0].path, "tb_counter.dut.count");
    assert_eq!(hits.hits[0].decl.file, "rtl/counter.v");
}
