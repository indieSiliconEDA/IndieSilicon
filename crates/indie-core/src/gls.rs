//! `indie gls`: gate-level simulation. The project's testbench runs against the synthesized
//! netlist plus the PDK's cell Verilog models, with Icarus, and the verdict logic is the one
//! of `indie sim` (`indie_tools::sim::evaluate`).
//!
//! Why a command of its own and not `indie sim --gate-level`: the inputs differ completely
//! (netlist and PDK models instead of `[sources]`, Icarus only, PDK macros), and a flag would
//! have meant editing `sim.rs`, which is already shared by the coverage and test tasks.
//! `indie gls` shares the run record format (`runs/gls/<time>/`) and the verdict code.
//!
//! The PDK models are compiled in functional mode: `-DFUNCTIONAL -DUNIT_DELAY=#0.1` (what the
//! SkyWater models require; `UNIT_DELAY` has no default and the models do not compile
//! without it). Cell models come first on the command line so the netlist and testbench
//! (which may carry their own `timescale`) are compiled after the models' `1ns/1ps`.

use std::time::Duration;

use anyhow::{Context, Result};
use indie_exec::{Arg, CancelToken};
use indie_tools::iverilog;
use indie_tools::sim::{Verdict, evaluate};
use indie_tools::{Diagnostic, Severity};

use crate::run::{EventSink, RunCtx, RunRecord};
use crate::sta::{PdkFile, latest_synth_netlist};
use crate::{Workspace, define_and_include_args};

const COMPILE_TIMEOUT: Duration = Duration::from_secs(600);
/// The delay of every functional cell (the SkyWater models do not compile without one). Not `#1`:
/// the stock testbenches sample 1 ns after the clock edge, and a 1 ns clock-to-Q then races with
/// the sample and fails a correct netlist (measured with the counter template). 0.1 ns keeps the
/// ordering of events; pass `--unit-delay "#1"` to use the PDK's documented value.
pub const DEFAULT_UNIT_DELAY: &str = "#0.1";

#[derive(Debug, Clone, Default)]
pub struct GlsOptions {
    /// The netlist to simulate. Default: `netlist.v` of the latest synth run.
    pub netlist: Option<std::path::PathBuf>,
    /// The PDK's cell Verilog models (and the UDP primitives they need), in compile order.
    pub cell_models: Vec<PdkFile>,
    /// Value of `-DUNIT_DELAY=`. Default [`DEFAULT_UNIT_DELAY`].
    pub unit_delay: Option<String>,
}

impl Workspace {
    pub fn gls(
        &self,
        opts: &GlsOptions,
        cancel: CancelToken,
        sink: EventSink<'_>,
    ) -> Result<RunRecord> {
        run(self, opts, cancel, sink)
    }
}

fn run(
    ws: &Workspace,
    opts: &GlsOptions,
    cancel: CancelToken,
    sink: EventSink<'_>,
) -> Result<RunRecord> {
    let sim = ws.project.manifest.sim.as_ref().context(
        "no [sim] section in indie.toml (add `testbench = [\"tb/*.v\"]` and `top = \"tb_name\"`)",
    )?;
    let tb = ws.project.testbench_files()?;
    anyhow::ensure!(
        !tb.is_empty(),
        "no testbench files match {:?}",
        sim.testbench
    );
    anyhow::ensure!(
        !opts.cell_models.is_empty(),
        "no cell models: pass --cell-models FILE, or --pdk NAME for an installed PDK"
    );
    let netlist = match &opts.netlist {
        Some(n) => n.clone(),
        None => latest_synth_netlist(ws)?,
    };
    anyhow::ensure!(netlist.is_file(), "{} does not exist", netlist.display());
    let unit_delay = opts.unit_delay.as_deref().unwrap_or(DEFAULT_UNIT_DELAY);
    anyhow::ensure!(
        !unit_delay.is_empty() && !unit_delay.contains(char::is_whitespace),
        "the unit delay {unit_delay:?} must be one word such as `#1`"
    );

    let iverilog_tool = ws.toolchain.resolve("iverilog")?;
    let vvp = ws.toolchain.resolve("vvp")?;
    let mut ctx = RunCtx::create(&ws.project.runs_dir(), "gls", cancel, sink)?;
    let dir = ctx.dir.clone();
    let image = dir.join("gls.vvp");

    let mut args: Vec<Arg> = vec![
        "-g2012".into(),
        Arg::PrefixedPath("-o".into(), image.clone()),
        "-s".into(),
        sim.top.as_str().into(),
        "-DFUNCTIONAL".into(),
        Arg::Lit(format!("-DUNIT_DELAY={unit_delay}")),
    ];
    args.extend(define_and_include_args(ws));
    for m in &opts.cell_models {
        args.push(Arg::Lit(m.for_tool(&iverilog_tool)?));
    }
    args.push(Arg::Path(netlist.clone()));
    args.extend(tb.iter().map(|f| Arg::from(f.as_path())));

    let out = ctx.exec(&iverilog_tool, &args, ws.project.root(), COMPILE_TIMEOUT)?;
    let text = format!("{}{}", out.stdout, out.stderr);
    ctx.diagnostics = iverilog::parse(&text, &|p| iverilog_tool.host_path(p));
    // A netlist has no parameters (it was synthesized with their defaults), so a testbench
    // override cannot be applied. Say so instead of leaving a bare elaboration error.
    if text.contains("parameter `") && text.contains("not found in") {
        ctx.diagnostics.push(Diagnostic::new(
            Severity::Note,
            "indie",
            "a gate-level netlist has no parameters (it was synthesized with their defaults): \
             remove parameter overrides from the DUT instance in the testbench",
        ));
    }
    if !out.success() || ctx.has_errors() {
        let summary = if out.cancelled {
            "cancelled".to_string()
        } else {
            format!(
                "iverilog compile failed ({} problem(s))",
                ctx.diagnostics.len()
            )
        };
        return ctx.finish(false, summary);
    }

    let run_timeout = Duration::from_secs(sim.timeout_s);
    // -n: $stop behaves like $finish (no interactive prompt).
    let out = ctx.exec(&vvp, &["-n".into(), Arg::Path(image)], &dir, run_timeout)?;
    let text = format!("{}{}", out.stdout, out.stderr);
    let (verdict, diags) = evaluate("vvp", &text, out.success(), &|p| {
        let host = vvp.host_path(p);
        if host.is_relative() {
            ws.project.root().join(host)
        } else {
            host
        }
    });
    ctx.diagnostics.extend(diags);

    for wave in ["waves.vcd", "waves.fst", "dump.vcd"] {
        let p = dir.join(wave);
        if p.is_file() {
            ctx.artifacts.push(p);
        }
    }
    ctx.metrics
        .insert("verdict".into(), serde_json::to_value(verdict)?);
    ctx.metrics.insert("simulator".into(), "vvp".into());
    ctx.metrics.insert(
        "netlist".into(),
        netlist.to_string_lossy().into_owned().into(),
    );
    ctx.metrics
        .insert("unit_delay".into(), unit_delay.to_string().into());
    ctx.metrics
        .insert("cell_model_files".into(), opts.cell_models.len().into());
    ctx.metrics
        .insert("sim_ms".into(), (out.duration_ms as u64).into());

    let summary = match (verdict, out.timed_out, out.cancelled) {
        (_, _, true) => "cancelled".to_string(),
        (_, true, _) => format!("timed out after {}s", sim.timeout_s),
        (Verdict::Pass, ..) => format!("GLS PASS (vvp, {} ms)", out.duration_ms),
        (Verdict::NoVerdict, ..) => "finished, but the testbench printed no PASS/FAIL".to_string(),
        (Verdict::Fail, ..) => format!(
            "GLS FAIL ({} problem(s)): the netlist does not behave like the RTL",
            ctx.diagnostics
                .iter()
                .filter(|d: &&Diagnostic| d.severity == Severity::Error)
                .count()
                .max(1)
        ),
    };
    ctx.finish(verdict != Verdict::Fail, summary)
}
