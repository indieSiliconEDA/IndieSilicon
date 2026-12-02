//! `Workspace::schematic` against real Yosys (`cargo test -p indie-core --test schematic -- --ignored`).
//! Needs yosys (PATH, `INDIE_TOOL_PATH` or `INDIE_OSS_CAD_SUITE`).

use indie_core::{CancelToken, Project, Toolchain, Workspace};
use indie_project::templates;

#[test]
fn missing_yosys_is_a_clear_error_and_leaves_no_run_dir() {
    use std::sync::Arc;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("p");
    templates::create(&dir, "demo", "counter").unwrap();
    let none = Toolchain::new(
        Arc::new(indie_exec::NativeBackend::with_search_dirs(vec![])),
        None,
        Default::default(),
    );
    let ws = Workspace::with_toolchain(Project::load(&dir).unwrap(), none);
    let err = ws.schematic(CancelToken::new(), &|_| {}).unwrap_err();
    assert!(err.to_string().contains("yosys"), "{err}");
    assert!(!ws.project.runs_dir().exists());
}

#[test]
#[ignore = "needs yosys"]
fn counter_template_gives_coarse_cells_with_source_locations() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("p");
    templates::create(&dir, "demo", "counter").unwrap();
    let ws = Workspace::with_toolchain(
        Project::load(&dir).unwrap(),
        Toolchain::detect(Default::default()),
    );
    let r = ws.schematic(CancelToken::new(), &|_| {}).unwrap();
    assert!(r.ok, "{r:#?}");
    assert!(r.run_dir.join("run.json").is_file());
    assert!(r.artifacts.iter().any(|a| a.ends_with("schematic.json")));

    let data = indie_core::schematic::load(&r.run_dir).unwrap();
    assert_eq!(data.index.top.as_deref(), Some("counter"));
    let top = &data.index.modules[0];
    // Coarse-grained: one adder, two muxes, one register; not eight gates per bit.
    let kinds: Vec<&str> = top.cells.iter().map(|c| c.kind.as_str()).collect();
    assert_eq!(
        kinds.iter().filter(|k| **k == "$add").count(),
        1,
        "{kinds:?}"
    );
    assert_eq!(
        kinds.iter().filter(|k| **k == "$mux").count(),
        2,
        "{kinds:?}"
    );
    assert_eq!(
        kinds.iter().filter(|k| k.contains("dff")).count(),
        1,
        "{kinds:?}"
    );
    // The adder points at the `count + 1'b1` line of the template.
    let add = top.cells.iter().find(|c| c.kind == "$add").unwrap();
    assert_eq!(add.src.len(), 1);
    assert_eq!(add.src[0].file, "rtl/counter.v");
    assert_eq!(add.src[0].line, 15);
    // Ports are declared in the source too.
    let clk = top.ports.iter().find(|p| p.name == "clk").unwrap();
    assert_eq!(clk.src[0].line, 6);
}

#[test]
#[ignore = "needs yosys"]
fn hierarchy_is_kept_and_instances_are_marked() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("p");
    templates::create(&dir, "demo", "counter").unwrap();
    std::fs::write(
        dir.join("rtl/wrap.v"),
        "module wrap(input clk, input rst, input en, output [7:0] q);\n  counter u_cnt(.clk(clk), .rst(rst), .en(en), .count(q));\nendmodule\n",
    )
    .unwrap();
    let toml = std::fs::read_to_string(dir.join("indie.toml")).unwrap();
    std::fs::write(
        dir.join("indie.toml"),
        toml.replace("top = \"counter\"", "top = \"wrap\""),
    )
    .unwrap();
    let ws = Workspace::with_toolchain(
        Project::load(&dir).unwrap(),
        Toolchain::detect(Default::default()),
    );
    let r = ws.schematic(CancelToken::new(), &|_| {}).unwrap();
    assert!(r.ok, "{r:#?}");
    let data = indie_core::schematic::load(&r.run_dir).unwrap();
    assert_eq!(data.index.top.as_deref(), Some("wrap"));
    let wrap = &data.index.modules[0];
    let inst = wrap.cells.iter().find(|c| c.name == "u_cnt").unwrap();
    assert_eq!(inst.instance_of.as_deref(), Some("counter"));
    assert_eq!(inst.src[0].line, 2);
    assert!(data.index.modules.iter().any(|m| m.name == "counter"));
}
