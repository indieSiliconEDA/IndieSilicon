//! `indie synth` with `[pdk]`.
//!
//! The ignored tests run a real Yosys against the real sky130_fd_sc_hd typical-corner
//! Liberty, placed inside a fake PDK tree laid out like ciel's. They need:
//! - `INDIE_TEST_SKY130_LIB`: path of `sky130_fd_sc_hd__tt_025C_1v80.lib` (not in the repo),
//! - Yosys (`INDIE_OSS_CAD_SUITE` or `INDIE_TOOL_PATH`; not YoWASP, whose sandbox cannot see
//!   absolute paths outside the project).
//!
//! `cargo test -p indie-core --test synth_pdk -- --ignored`

use std::path::{Path, PathBuf};
use std::sync::Arc;

use indie_core::synth::{PdkTarget, run_with_pdk};
use indie_core::{CancelToken, Project, Toolchain, Workspace};
use indie_exec::NativeBackend;
use indie_pdk::{Catalog, Inventory, paths};
use indie_project::templates;

fn counter_project(dir: &Path, extra_toml: &str) -> Project {
    templates::create(dir, "demo", "counter").unwrap();
    let toml = dir.join("indie.toml");
    let mut text = std::fs::read_to_string(&toml).unwrap();
    text.push_str(extra_toml);
    std::fs::write(&toml, text).unwrap();
    Project::load(dir).unwrap()
}

const PDK_TOML: &str =
    "\n[pdk]\nname = \"sky130A\"\n\n[constraints]\nclock_port = \"clk\"\nclock_period_ns = 10.0\n";

#[test]
fn missing_pdk_fails_before_creating_a_run() {
    let tmp = tempfile::tempdir().unwrap();
    // No Docker, no WSL: a Windows or macOS host has no Linux backend at all, a Linux host
    // has no installed PDK. Either way synthesis stops before a run directory exists.
    let toolchain = Toolchain::new(
        Arc::new(NativeBackend::from_env()),
        None,
        Default::default(),
    );
    let ws = Workspace::with_toolchain(counter_project(&tmp.path().join("p"), PDK_TOML), toolchain);
    let err = ws.synth(CancelToken::new(), &|_| {}).unwrap_err();
    assert!(!ws.project.runs_dir().exists(), "{err:#}");
}

/// `<scratch>/sky130A/...` laid out like ciel's tree, with the real typical liberty.
fn fake_sky130_with_real_liberty(root: &Path) -> paths::PdkPaths {
    let lib_src = std::env::var_os("INDIE_TEST_SKY130_LIB")
        .map(PathBuf::from)
        .expect("INDIE_TEST_SKY130_LIB must point at sky130_fd_sc_hd__tt_025C_1v80.lib");
    let dir = root.join("sky130A");
    let lib = dir.join("libs.ref/sky130_fd_sc_hd");
    let touch = |rel: &str| {
        let p = lib.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    };
    for f in [
        "lef/sky130_fd_sc_hd.lef",
        "techlef/sky130_fd_sc_hd__nom.tlef",
        "gds/sky130_fd_sc_hd.gds",
        "verilog/sky130_fd_sc_hd.v",
    ] {
        touch(f);
    }
    std::fs::create_dir_all(lib.join("lib")).unwrap();
    std::fs::copy(&lib_src, lib.join("lib/sky130_fd_sc_hd__tt_025C_1v80.lib")).unwrap();
    let inv = Inventory::from_host_dir(&dir).unwrap();
    let root_str = root.to_string_lossy().replace('\\', "/");
    paths::resolve(
        Catalog::embedded().find("sky130A").unwrap(),
        &root_str,
        None,
        &inv,
    )
    .unwrap()
}

fn scratch() -> tempfile::TempDir {
    // Keep the 12 MB liberty copy off the system drive: use the worktree's ignored .scratch.
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.scratch/tmp");
    std::fs::create_dir_all(&base).unwrap();
    tempfile::tempdir_in(base).unwrap()
}

fn workspace(tmp: &Path, extra_toml: &str, rtl: Option<(&str, &str)>) -> (Workspace, PdkTarget) {
    let project = counter_project(&tmp.join("p"), extra_toml);
    if let Some((name, text)) = rtl {
        std::fs::write(project.root().join("rtl").join(name), text).unwrap();
    }
    let toolchain = Toolchain::detect(Default::default());
    let yosys = toolchain
        .resolve("yosys")
        .expect("a native yosys (INDIE_OSS_CAD_SUITE)");
    let paths = fake_sky130_with_real_liberty(&tmp.join("pdks"));
    (
        Workspace::with_toolchain(project, toolchain),
        PdkTarget { paths, yosys },
    )
}

#[test]
#[ignore = "needs yosys and INDIE_TEST_SKY130_LIB (real sky130 liberty)"]
fn counter_maps_to_sky130_cells_with_area() {
    let tmp = scratch();
    let (ws, target) = workspace(tmp.path(), PDK_TOML, None);
    let rec = run_with_pdk(&ws, target, CancelToken::new(), &|_| {}).unwrap();
    assert!(rec.ok, "{}: {:#?}", rec.summary, rec.diagnostics);
    let stats = &rec.metrics["stats"];
    let area = stats["area_um2"].as_f64().unwrap();
    assert!(area > 0.0, "{stats}");
    assert_eq!(stats["seq_cells"], 8, "8 flip-flops: {stats}");
    let by_lib = stats["cells_by_lib_cell"].as_object().unwrap();
    assert!(by_lib.keys().all(|k| k.starts_with("sky130_fd_sc_hd__")));
    assert_eq!(by_lib["sky130_fd_sc_hd__dfxtp_1"], 8);
    assert_eq!(rec.metrics["pdk"]["name"], "sky130A");
    let netlist = std::fs::read_to_string(rec.run_dir.join("netlist.v")).unwrap();
    assert!(netlist.contains("sky130_fd_sc_hd__dfxtp_1"));
    // the script names the clock period in picoseconds
    let script = std::fs::read_to_string(rec.run_dir.join("synth.ys")).unwrap();
    assert!(script.contains("abc -D 10000 -liberty"), "{script}");
    println!("indie area_um2 = {area}, summary = {}", rec.summary);
}

#[test]
#[ignore = "needs yosys and INDIE_TEST_SKY130_LIB (real sky130 liberty)"]
fn seeded_defects_become_coded_diagnostics_at_the_right_line() {
    let rtl = "module bad (\n\
               \x20   input  wire       sel,\n\
               \x20   input  wire [3:0] d,\n\
               \x20   output reg  [3:0] q,\n\
               \x20   output wire       z\n\
               );\n\
               \x20   wire floating;\n\
               \x20   always @* begin\n\
               \x20       if (sel)\n\
               \x20           q = d;\n\
               \x20   end\n\
               \x20   assign z = floating & sel;\n\
               endmodule\n";
    let tmp = scratch();
    let (mut ws, target) = workspace(tmp.path(), PDK_TOML, Some(("bad.v", rtl)));
    // top = bad, and only that file
    let toml = ws.project.root().join("indie.toml");
    let text = std::fs::read_to_string(&toml)
        .unwrap()
        .replace("top = \"counter\"", "top = \"bad\"")
        .replace(
            "rtl = [\"rtl/**/*.v\", \"rtl/**/*.sv\"]",
            "rtl = [\"rtl/bad.v\"]",
        );
    std::fs::write(&toml, text).unwrap();
    ws.project = Project::load(ws.project.root()).unwrap();

    let rec = run_with_pdk(&ws, target, CancelToken::new(), &|_| {}).unwrap();
    let find = |code: &str| {
        rec.diagnostics
            .iter()
            .find(|d| d.code.as_deref() == Some(code))
            .unwrap_or_else(|| panic!("no {code} in {:#?}", rec.diagnostics))
    };
    let latch = find("LATCH");
    assert_eq!(latch.line, Some(8), "the `always @*` line: {latch:?}");
    assert!(latch.file.as_ref().unwrap().ends_with("rtl/bad.v"));
    assert!(latch.message.contains("bad.q"), "{}", latch.message);
    let undriven = find("UNDRIVEN");
    assert_eq!(undriven.line, Some(7), "the declaration: {undriven:?}");
    assert!(undriven.message.contains("floating"));
    // the latch has no sky130 latch match for `$_DLATCH_`: area still counts the mapped cells
    assert!(rec.metrics["stats"]["area_um2"].as_f64().unwrap() > 0.0);
}
