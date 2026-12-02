//! `indie sta` and `indie gls`: a fake `sta` that replays real OpenSTA reports (always run),
//! and the real tools on a real sky130 netlist (`--ignored`, see `real_sky130`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use indie_core::gls::GlsOptions;
use indie_core::sta::{PdkFile, StaOptions};
use indie_core::{CancelToken, Severity, Workspace};
use indie_exec::{NativeBackend, Toolchain};
use indie_project::{Project, templates};

const FIXTURES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../indie-tools/tests/fixtures/opensta"
);

const CONSTRAINTS: &str = "\n[constraints]\nclock_port = \"clk\"\nclock_period_ns = 20.0\n";

fn project(dir: &Path, extra_toml: &str) -> Project {
    templates::create(dir, "chip", "counter").unwrap();
    let toml = dir.join("indie.toml");
    let mut text = std::fs::read_to_string(&toml).unwrap();
    if extra_toml.contains("[backends]") {
        text = text.replace(
            "[backends]
",
            "",
        );
    }
    text.push_str(extra_toml);
    std::fs::write(&toml, text).unwrap();
    Project::load(dir).unwrap()
}

/// A fake `sta` that prints `out.txt` from its own directory.
fn fake_sta(bin: &Path, report: &str) {
    std::fs::create_dir_all(bin).unwrap();
    std::fs::copy(Path::new(FIXTURES).join(report), bin.join("out.txt")).unwrap();
    #[cfg(windows)]
    std::fs::write(
        bin.join("sta.cmd"),
        "@echo off\r\ntype \"%~dp0out.txt\"\r\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = bin.join("sta");
        std::fs::write(&path, "#!/bin/sh\ncat \"$(dirname \"$0\")/out.txt\"\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn workspace(tmp: &Path, report: &str, extra_toml: &str) -> (Workspace, StaOptions) {
    let project = project(&tmp.join("chip"), extra_toml);
    let bin = tmp.join("bin");
    fake_sta(&bin, report);
    let toolchain = Toolchain::new(
        Arc::new(NativeBackend::with_search_dirs(vec![bin])),
        None,
        Default::default(),
    );
    let netlist = tmp.join("netlist.v");
    std::fs::copy(
        Path::new(FIXTURES).join("counter_sky130_netlist.v"),
        &netlist,
    )
    .unwrap();
    let opts = StaOptions {
        netlist: Some(netlist),
        liberty: vec![PdkFile::Backend("/pdk/tt.lib".into())],
        ..Default::default()
    };
    (Workspace::with_toolchain(project, toolchain), opts)
}

#[test]
fn met_timing_gives_metrics_and_a_generated_sdc() {
    let tmp = tempfile::tempdir().unwrap();
    let (ws, opts) = workspace(tmp.path(), "counter_20ns.txt", CONSTRAINTS);
    let rec = ws.sta(&opts, CancelToken::new(), &|_| {}).unwrap();
    assert!(rec.ok, "{rec:#?}");
    assert!(
        rec.summary.contains("timing met at 20 ns (50.0 MHz)"),
        "{}",
        rec.summary
    );
    assert_eq!(rec.metrics["wns_ns"], 14.91);
    assert_eq!(rec.metrics["whs_ns"], 0.441);
    assert_eq!(rec.metrics["tns_ns"], 0.0);
    assert_eq!(rec.metrics["paths"].as_array().unwrap().len(), 4);
    assert!(rec.metrics["power_mw"].as_f64().unwrap() > 0.0);
    assert_eq!(rec.errors(), 0, "{:#?}", rec.diagnostics);

    let sdc = std::fs::read_to_string(rec.run_dir.join("constraints.sdc")).unwrap();
    assert!(
        sdc.contains("create_clock -name {clk} -period 20 [get_ports {clk}]"),
        "{sdc}"
    );
    assert!(sdc.contains("set_input_delay 4.0000"), "{sdc}");
    let tcl = std::fs::read_to_string(rec.run_dir.join("sta.tcl")).unwrap();
    assert!(tcl.contains("read_liberty \"/pdk/tt.lib\""), "{tcl}");
    assert!(tcl.contains("link_design \"counter\""), "{tcl}");
    assert!(rec.run_dir.join("timing.rpt").is_file());
    assert!(ws.latest_run("sta").is_some());
}

#[test]
fn violations_fail_the_run_with_one_error_per_path() {
    let tmp = tempfile::tempdir().unwrap();
    let (ws, mut opts) = workspace(tmp.path(), "counter_1ns.txt", CONSTRAINTS);
    opts.period_ns = Some(1.0);
    let rec = ws.sta(&opts, CancelToken::new(), &|_| {}).unwrap();
    assert!(!rec.ok);
    assert!(
        rec.summary.starts_with("TIMING VIOLATED at 1 ns"),
        "{}",
        rec.summary
    );
    assert_eq!(rec.metrics["wns_ns"], -0.426);
    assert_eq!(rec.metrics["tns_ns"], -1.115);
    let errors: Vec<_> = rec
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .collect();
    assert!(errors.len() >= 2, "{errors:#?}");
    assert!(
        errors[0]
            .message
            .contains("setup violation: _40_ -> _47_ slack -0.426"),
        "{}",
        errors[0].message
    );
    let sdc = std::fs::read_to_string(rec.run_dir.join("constraints.sdc")).unwrap();
    assert!(
        sdc.contains("-period 1 ") && sdc.contains("set_input_delay 0.2000"),
        "{sdc}"
    );
}

#[test]
fn bad_inputs_are_refused_before_a_run_directory_exists() {
    let tmp = tempfile::tempdir().unwrap();
    let (ws, opts) = workspace(tmp.path(), "counter_20ns.txt", "");
    let err = ws.sta(&opts, CancelToken::new(), &|_| {}).unwrap_err();
    assert!(err.to_string().contains("[constraints]"), "{err}");

    let tmp = tempfile::tempdir().unwrap();
    let (ws, mut opts) = workspace(tmp.path(), "counter_20ns.txt", CONSTRAINTS);
    opts.period_ns = Some(0.0);
    let err = ws.sta(&opts, CancelToken::new(), &|_| {}).unwrap_err();
    assert!(err.to_string().contains("positive"), "{err}");
    opts.period_ns = None;
    opts.liberty.clear();
    let err = ws.sta(&opts, CancelToken::new(), &|_| {}).unwrap_err();
    assert!(err.to_string().contains("Liberty"), "{err}");
    assert!(!ws.project.runs_dir().join("sta").exists());

    let err = ws
        .gls(&GlsOptions::default(), CancelToken::new(), &|_| {})
        .unwrap_err();
    assert!(err.to_string().contains("cell models"), "{err}");
}

#[test]
fn default_netlist_is_the_latest_synth_run() {
    let tmp = tempfile::tempdir().unwrap();
    let (ws, mut opts) = workspace(tmp.path(), "counter_20ns.txt", CONSTRAINTS);
    opts.netlist = None;
    let err = ws.sta(&opts, CancelToken::new(), &|_| {}).unwrap_err();
    assert!(err.to_string().contains("indie synth"), "{err}");
    let synth = ws.project.runs_dir().join("synth");
    std::fs::create_dir_all(synth.join("20260101-000000")).unwrap();
    std::fs::copy(
        Path::new(FIXTURES).join("counter_sky130_netlist.v"),
        synth.join("20260101-000000/netlist.v"),
    )
    .unwrap();
    std::fs::write(synth.join("latest"), "20260101-000000").unwrap();
    let rec = ws.sta(&opts, CancelToken::new(), &|_| {}).unwrap();
    assert!(rec.ok, "{rec:#?}");
}

/// The real thing: sky130 netlist made by raw Yosys, OpenSTA and Icarus in the engine image.
///
/// Needs Docker with the engine image (`INDIE_DOCKER_IMAGE`, default `indie-engine:local`)
/// and `INDIE_TEST_SKY130_ROOT`: a PDK_ROOT holding `sky130A/libs.ref/sky130_fd_sc_hd/` with
/// `lib/sky130_fd_sc_hd__tt_025C_1v80.lib` and `verilog/{sky130_fd_sc_hd.v,primitives.v}`
/// (copied out of a PDK install; the test reads nothing else).
#[test]
#[ignore = "needs Docker, the engine image and INDIE_TEST_SKY130_ROOT (sky130 liberty + cell models)"]
fn real_sky130() {
    let root = PathBuf::from(
        std::env::var("INDIE_TEST_SKY130_ROOT").expect("INDIE_TEST_SKY130_ROOT is not set"),
    );
    let root = std::path::absolute(root).unwrap();
    let image = std::env::var("INDIE_DOCKER_IMAGE").unwrap_or("indie-engine:local".into());
    let slash = |p: &Path| p.to_string_lossy().replace('\\', "/");
    // Under the repository's ignored .scratch/, not C:, so Docker can mount it.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.scratch/it-5d-sta-gls");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = std::path::absolute(&dir).unwrap();
    let toml = format!(
        "{CONSTRAINTS}\n[backends]\niverilog = \"docker\"\nvvp = \"docker\"\nyosys = \"docker\"\nsta = \"docker\"\n\n\
         [backends.docker]\nimage = \"{image}\"\nmounts = [{{ host = \"{}\", container = \"/pdk\", read_only = true }}]\n",
        slash(&root)
    );
    let project = project(&dir.join("chip"), &toml);
    // A netlist has no parameters, so the testbench must not override the DUT's.
    let tb = dir.join("chip/tb/tb_counter.v");
    let text = std::fs::read_to_string(&tb)
        .unwrap()
        .replace("counter #(.WIDTH(8)) dut", "counter dut");
    std::fs::write(&tb, text).unwrap();
    let ws = Workspace::open(project.root()).unwrap();
    let cancel = CancelToken::new();

    // 1. Map the counter to sky130 with a raw Yosys script (dfflibmap + abc with the liberty).
    let lib_rel = "sky130A/libs.ref/sky130_fd_sc_hd/lib/sky130_fd_sc_hd__tt_025C_1v80.lib";
    let lib = format!("/pdk/{lib_rel}");
    let script = dir.join("chip/map.ys");
    std::fs::write(
        &script,
        format!(
            "read_verilog -sv rtl/counter.v\nsynth -top counter -flatten\ndfflibmap -liberty {lib}\n\
             abc -liberty {lib} -D 20000\n\
             hilomap -singleton -hicell sky130_fd_sc_hd__conb_1 HI -locell sky130_fd_sc_hd__conb_1 LO\n\
             opt_clean -purge\nwrite_verilog -noattr -noexpr -nohex -nodec netlist.v\n"
        ),
    )
    .unwrap();
    let yosys = ws.toolchain.resolve("yosys").unwrap();
    let out = yosys
        .run(
            &["-q".into(), "-s".into(), script.as_path().into()],
            ws.project.root(),
            Some(std::time::Duration::from_secs(300)),
            &cancel,
            &|_, _| {},
        )
        .unwrap();
    assert!(out.success(), "{}{}", out.stdout, out.stderr);
    let netlist = ws.project.root().join("netlist.v");
    assert!(netlist.is_file());

    // 2. STA: met at 50 MHz, violated at an impossible period.
    let sta = |period: Option<f64>| {
        let opts = StaOptions {
            netlist: Some(netlist.clone()),
            liberty: vec![PdkFile::Host(root.join(lib_rel))],
            period_ns: period,
            paths: Some(3),
        };
        ws.sta(&opts, CancelToken::new(), &|_| {}).unwrap()
    };
    let ok = sta(None);
    assert!(ok.ok, "{ok:#?}");
    assert!(
        ok.metrics["wns_ns"].as_f64().unwrap() > 0.0,
        "{}",
        ok.summary
    );
    let bad = sta(Some(1.0));
    assert!(!bad.ok, "{bad:#?}");
    assert!(
        bad.metrics["wns_ns"].as_f64().unwrap() < 0.0,
        "{}",
        bad.summary
    );
    eprintln!("sta 20 ns: {}\nsta 1 ns: {}", ok.summary, bad.summary);

    // 3. GLS: the RTL testbench passes on the netlist; a broken netlist fails it.
    let model =
        |p: &str| PdkFile::Host(root.join(format!("sky130A/libs.ref/sky130_fd_sc_hd/verilog/{p}")));
    let gls = |netlist: &Path| {
        let opts = GlsOptions {
            netlist: Some(netlist.to_path_buf()),
            cell_models: vec![model("primitives.v"), model("sky130_fd_sc_hd.v")],
            unit_delay: None,
        };
        ws.gls(&opts, CancelToken::new(), &|_| {}).unwrap()
    };
    assert!(
        ws.sim(CancelToken::new(), &|_| {}).unwrap().ok,
        "the RTL simulation must pass first"
    );
    let pass = gls(&netlist);
    assert!(pass.ok, "{pass:#?}");
    let broken = ws.project.root().join("broken.v");
    std::fs::write(
        &broken,
        std::fs::read_to_string(&netlist)
            .unwrap()
            .replace("sky130_fd_sc_hd__nor2_1", "sky130_fd_sc_hd__nand2_1"),
    )
    .unwrap();
    let fail = gls(&broken);
    assert!(!fail.ok, "{fail:#?}");
    assert_eq!(
        fail.metrics["verdict"], "fail",
        "a wrong netlist must fail in simulation, not at compile time"
    );
    eprintln!("gls: {}\ngls broken: {}", pass.summary, fail.summary);
}
