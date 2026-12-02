//! `indie sta`: pre-layout static timing analysis of a mapped netlist with OpenSTA.
//!
//! Inputs: a gate-level netlist (default: `netlist.v` of the latest `runs/synth/` run), the
//! PDK's Liberty file(s), and `[constraints]` of indie.toml. We write `constraints.sdc` (an
//! ideal clock on `clock_port`, and `io_delay_fraction` of the period as input and output
//! delay on every other port) and `sta.tcl` into `runs/sta/<time>/`, run `sta` (or `openroad`,
//! which embeds it) and parse the reports. No wire parasitics and an ideal clock: this is the
//! logic-only estimate you get right after synthesis, not signoff timing.
//!
//! Metrics in `run.json` use the names of `indie-flow`'s `FlowMetrics`: `wns_ns` (worst setup
//! slack, positive = met), `tns_ns`, `whs_ns` (worst hold slack), plus `power_mw`, `paths`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use indie_exec::{Arg, CancelToken, ResolvedTool};
use indie_tools::opensta::{self, PathKind, StaPath, StaScript};
use indie_tools::{Diagnostic, Severity};
use serde_json::json;

use crate::Workspace;
use crate::run::{EventSink, RunCtx, RunRecord};

const STA_TIMEOUT: Duration = Duration::from_secs(600);
const DEFAULT_PATHS: usize = 5;

/// A PDK file a tool has to read, as the caller knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdkFile {
    /// A file on this machine (translated to the backend's path, so it must be reachable
    /// from it: inside the project, or a Docker mount).
    Host(PathBuf),
    /// A path inside the backend already (what `indie pdk paths` prints for WSL or Docker).
    Backend(String),
}

impl PdkFile {
    /// The path the tool sees, with '/' separators (TCL and Verilog tools want them).
    pub fn for_tool(&self, tool: &ResolvedTool) -> Result<String> {
        let s = match self {
            PdkFile::Host(p) => tool
                .backend
                .to_backend_path(p)
                .with_context(|| format!("{} is not visible to {}", p.display(), tool.name))?,
            PdkFile::Backend(s) => s.clone(),
        };
        Ok(s.replace('\\', "/"))
    }
}

/// Overrides and inputs of one `indie sta` run.
#[derive(Debug, Clone, Default)]
pub struct StaOptions {
    /// The netlist to time. Default: `netlist.v` of the latest synth run.
    pub netlist: Option<PathBuf>,
    /// Liberty files (one corner). Required: the project has no PDK discovery of its own.
    pub liberty: Vec<PdkFile>,
    /// Overrides `[constraints] clock_period_ns` (to ask "does it close at 100 MHz?").
    pub period_ns: Option<f64>,
    /// Paths to report per check (setup, hold). Default 5.
    pub paths: Option<usize>,
}

impl Workspace {
    pub fn sta(
        &self,
        opts: &StaOptions,
        cancel: CancelToken,
        sink: EventSink<'_>,
    ) -> Result<RunRecord> {
        run(self, opts, cancel, sink)
    }
}

/// The netlist of the latest `indie synth` run (or of PDK synthesis, which writes the same
/// `runs/synth/<time>/netlist.v`).
pub(crate) fn latest_synth_netlist(ws: &Workspace) -> Result<PathBuf> {
    let base = ws.project.runs_dir().join("synth");
    let name = std::fs::read_to_string(base.join("latest")).with_context(|| {
        format!(
            "no synthesis run found in {}: run `indie synth` first, or pass --netlist",
            base.display()
        )
    })?;
    let netlist = base.join(name.trim()).join("netlist.v");
    anyhow::ensure!(
        netlist.is_file(),
        "{} does not exist: the latest synth run wrote no netlist; pass --netlist",
        netlist.display()
    );
    Ok(netlist)
}

fn run(
    ws: &Workspace,
    opts: &StaOptions,
    cancel: CancelToken,
    sink: EventSink<'_>,
) -> Result<RunRecord> {
    let manifest = &ws.project.manifest;
    let constraints = manifest.constraints.as_ref().context(
        "no [constraints] section in indie.toml (add `clock_port = \"clk\"` and `clock_period_ns = 20.0`)",
    )?;
    let period = opts.period_ns.unwrap_or(constraints.clock_period_ns);
    anyhow::ensure!(
        period.is_finite() && period > 0.0,
        "the clock period must be positive (got {period} ns)"
    );
    let fraction = constraints.io_delay_fraction;
    anyhow::ensure!(
        (0.0..1.0).contains(&fraction),
        "[constraints] io_delay_fraction must be in 0..1 (got {fraction})"
    );
    anyhow::ensure!(
        opensta::is_plain_port_name(&constraints.clock_port),
        "[constraints] clock_port {:?} is not a plain port name",
        constraints.clock_port
    );
    anyhow::ensure!(
        !opts.liberty.is_empty(),
        "no Liberty file: pass --liberty FILE, or --pdk NAME for an installed PDK"
    );
    let netlist = match &opts.netlist {
        Some(n) => n.clone(),
        None => latest_synth_netlist(ws)?,
    };
    anyhow::ensure!(netlist.is_file(), "{} does not exist", netlist.display());

    let tool = match ws.toolchain.resolve("sta") {
        Ok(t) => t,
        Err(sta_err) => ws
            .toolchain
            .resolve("openroad")
            .map_err(|_| anyhow::Error::from(sta_err))
            .context("OpenSTA is needed (`sta`, or `openroad` which contains it)")?,
    };

    let mut ctx = RunCtx::create(&ws.project.runs_dir(), "sta", cancel, sink)?;
    let sdc_path = ctx.dir.join("constraints.sdc");
    let tcl_path = ctx.dir.join("sta.tcl");
    std::fs::write(
        &sdc_path,
        opensta::sdc(&constraints.clock_port, period, fraction),
    )?;
    let liberty: Vec<String> = opts
        .liberty
        .iter()
        .map(|f| f.for_tool(&tool))
        .collect::<Result<_>>()?;
    let host = |p: &Path| PdkFile::Host(p.to_path_buf()).for_tool(&tool);
    let tcl = opensta::tcl_script(&StaScript {
        liberty: &liberty,
        netlist: &host(&netlist)?,
        top: &manifest.project.top,
        sdc: &host(&sdc_path)?,
        paths: opts.paths.unwrap_or(DEFAULT_PATHS),
    });
    std::fs::write(&tcl_path, tcl)?;

    let args: Vec<Arg> = vec![
        "-no_splash".into(),
        "-exit".into(),
        Arg::Path(tcl_path.clone()),
    ];
    let out = ctx.exec(&tool, &args, ws.project.root(), STA_TIMEOUT)?;
    let text = format!("{}{}", out.stdout, out.stderr);
    let report_path = ctx.dir.join("timing.rpt");
    std::fs::write(&report_path, &out.stdout)?;
    ctx.artifacts.extend([sdc_path, tcl_path, report_path]);

    let report = opensta::parse_report(&text);
    ctx.diagnostics = opensta::parse_messages(&text);
    if !out.success() && !out.cancelled && !ctx.has_errors() {
        let tail: Vec<&str> = text.lines().rev().take(5).collect();
        ctx.diagnostics.push(Diagnostic::new(
            Severity::Error,
            "opensta",
            format!(
                "{} exited with {:?}: {}",
                tool.name,
                out.exit_code,
                tail.into_iter().rev().collect::<Vec<_>>().join(" | ")
            ),
        ));
    }

    let mut violated = false;
    for (kind, label, slack) in [
        (PathKind::Setup, "setup", report.setup_slack_ns),
        (PathKind::Hold, "hold", report.hold_slack_ns),
    ] {
        if slack.is_some_and(|s| s < 0.0) {
            violated = true;
            let mut paths: Vec<&StaPath> = report
                .paths
                .iter()
                .filter(|p| p.kind == kind && p.violated)
                .collect();
            paths.sort_by(|a, b| a.slack_ns.total_cmp(&b.slack_ns));
            for p in paths {
                ctx.diagnostics.push(Diagnostic::new(
                    Severity::Error,
                    "opensta",
                    format!(
                        "{label} violation: {} -> {} slack {:.3} ns ({} stages, period {period} ns)",
                        p.startpoint, p.endpoint, p.slack_ns, p.stages
                    ),
                ));
            }
        }
    }
    if report.setup_slack_ns.is_none() && out.success() {
        ctx.diagnostics.push(Diagnostic::new(
            Severity::Error,
            "opensta",
            format!(
                "no constrained timing paths: is `{}` the clock port and does it reach the registers?",
                constraints.clock_port
            ),
        ));
    }

    let m = &mut ctx.metrics;
    for (k, v) in [
        ("wns_ns", report.setup_slack_ns),
        ("tns_ns", report.setup_tns_ns),
        ("whs_ns", report.hold_slack_ns),
        ("power_mw", report.power_mw),
    ] {
        if let Some(v) = v {
            m.insert(k.into(), json!(v));
        }
    }
    m.insert("clock_period_ns".into(), json!(period));
    m.insert("clock_port".into(), json!(constraints.clock_port));
    m.insert("io_delay_fraction".into(), json!(fraction));
    m.insert("sta_tool".into(), json!(tool.name));
    m.insert("paths".into(), serde_json::to_value(&report.paths)?);

    let ok = out.success() && !ctx.has_errors();
    let mhz = 1000.0 / period;
    let summary = if out.cancelled {
        "cancelled".to_string()
    } else if ok {
        format!(
            "timing met at {period} ns ({mhz:.1} MHz): setup slack {:.3} ns, hold slack {:.3} ns",
            report.setup_slack_ns.unwrap_or_default(),
            report.hold_slack_ns.unwrap_or_default()
        )
    } else if violated {
        format!(
            "TIMING VIOLATED at {period} ns ({mhz:.1} MHz): worst setup slack {} ns, TNS {} ns, worst hold slack {} ns",
            fmt3(report.setup_slack_ns),
            fmt3(report.setup_tns_ns),
            fmt3(report.hold_slack_ns)
        )
    } else {
        format!(
            "OpenSTA failed ({} error(s))",
            ctx.diagnostics
                .iter()
                .filter(|d| d.severity == Severity::Error)
                .count()
                .max(1)
        )
    };
    ctx.finish(ok, summary)
}

fn fmt3(v: Option<f64>) -> String {
    v.map_or("n/a".into(), |v| format!("{v:.3}"))
}
