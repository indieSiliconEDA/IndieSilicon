//! `indie signoff [RUN_DIR]`: parse the signoff reports of a flow run and say whether the
//! design is signoff-clean. All of the work is in `indie-signoff`; this prints.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use indie_flow::rundir;
use indie_pdk::Catalog;
use indie_project::Project;
use indie_signoff::report::{ReportInput, Require, RunMeta, gate, render_html};
use indie_signoff::{CheckStatus, collect::collect, manufacturing_ready};

use super::Ctx;

/// Check the signoff results of a flow run (timing at every corner, DRC, LVS, antenna, ...).
///
/// Exits 1 unless every required check passed on a PDK that can be manufactured. A report
/// that is missing counts as "not run", never as a pass. Learning PDKs are never ready.
#[derive(clap::Args)]
#[command(after_help = "Examples:\n  \
indie signoff                       the latest flow run\n  \
indie signoff runs/flow/20261130-111347\n  \
indie --json signoff                machine-readable result")]
pub struct Args {
    /// The flow run directory (default: the latest run of `indie flow`).
    run: Option<PathBuf>,
    /// The PDK to judge the run against (default: `[pdk] name` of indie.toml).
    #[arg(long, value_name = "NAME")]
    pdk: Option<String>,
    /// Write a self-contained HTML report (print it to get a PDF).
    #[arg(long, value_name = "PATH")]
    report: Option<PathBuf>,
    /// CI gate: exit 1 unless signoff-clean on a PDK that can be manufactured. Never passes on a
    /// Learning PDK. (This is also the default exit rule; the flag makes the intent explicit.)
    #[arg(long, conflicts_with = "require")]
    require_ready: bool,
    /// CI gate: `clean` passes when every required check passes, with no claim about the PDK
    /// (the gate for Learning PDKs).
    #[arg(long, value_enum, value_name = "LEVEL")]
    require: Option<RequireArg>,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum RequireArg {
    Clean,
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let project = Project::discover(&ctx.dir);
    let run_dir = match (&args.run, &project) {
        (Some(p), _) => absolute(&ctx.dir, p),
        (None, Ok(project)) => latest_run(project)?,
        (None, Err(e)) => return Err(anyhow!("{e}; pass the run directory")),
    };
    if rundir::recorded_no_steps(&run_dir) {
        return Err(anyhow!(
            "{} recorded no flow steps (the run failed before any step started), so there is nothing to check; see its log.txt, then run `indie flow` again",
            run_dir.display()
        ));
    }
    let pdk_name = match (&args.pdk, &project) {
        (Some(n), _) => n.clone(),
        (None, Ok(p)) => p
            .manifest
            .pdk
            .as_ref()
            .map(|p| p.name.clone())
            .ok_or_else(|| anyhow!("indie.toml has no [pdk] section; pass --pdk NAME"))?,
        (None, Err(e)) => return Err(anyhow!("{e}; pass --pdk NAME")),
    };
    let catalog = Catalog::embedded();
    let pdk = catalog.find(&pdk_name)?;

    let result = collect(&run_dir);
    let verdict = manufacturing_ready(&result, pdk.class);
    let gated = match args.require {
        Some(RequireArg::Clean) => Some(gate(&result, pdk.class, Require::Clean)),
        None if args.require_ready => Some(gate(&result, pdk.class, Require::Ready)),
        None => None,
    };
    // Without a gate flag the exit rule stays 7A's: ready or exit 1.
    let pass = gated.as_ref().map_or(verdict.ready, |g| g.pass);

    if let Some(path) = &args.report {
        let design = design_name(&run_dir, project.as_ref().ok());
        let meta = RunMeta::from_run_dir(&run_dir);
        let html = render_html(&ReportInput {
            design: &design,
            pdk: &pdk.name,
            pdk_class: pdk.class,
            result: &result,
            meta: &meta,
        });
        let path = absolute(&ctx.dir, path);
        std::fs::write(&path, html).with_context(|| format!("writing {}", path.display()))?;
        if !ctx.json {
            println!("report written to {}", path.display());
        }
    }

    if ctx.json {
        let out = serde_json::json!({
            "ok": pass,
            "run_dir": run_dir,
            "pdk": pdk.name,
            "pdk_class": pdk.class.to_string(),
            "ready": verdict.ready,
            "gate": gated,
            "blockers": verdict.blockers,
            "notes": verdict.notes,
            "checks": result.checks,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(pass);
    }

    println!(
        "signoff of {} on {} ({})\n",
        run_dir.display(),
        pdk.name,
        pdk.class
    );
    for c in &result.checks {
        let status = match c.status {
            CheckStatus::Pass => "pass",
            CheckStatus::Fail => "FAIL",
            CheckStatus::NotRun => "not run",
        };
        let name = match &c.scope {
            Some(s) => format!("{} ({s})", c.kind.label()),
            None => c.kind.label().to_string(),
        };
        println!("{status:<8}{name:<46}{}", c.summary);
    }
    println!();
    if verdict.ready {
        println!("READY: signoff-clean on {}", pdk.name);
    } else {
        println!("NOT READY");
        for b in &verdict.blockers {
            println!("  - {b}");
        }
    }
    for n in &verdict.notes {
        println!("  note: {n}");
    }
    if let Some(g) = &gated {
        println!(
            "gate: {} ({})",
            if g.pass { "PASS" } else { "FAIL" },
            g.message
        );
    }
    Ok(pass)
}

/// `DESIGN_NAME` of the run's `config.json`, else the project's top module.
fn design_name(run_dir: &Path, project: Option<&Project>) -> String {
    std::fs::read_to_string(run_dir.join("config.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["DESIGN_NAME"].as_str().map(String::from))
        .or_else(|| project.map(|p| p.manifest.project.top.clone()))
        .unwrap_or_else(|| "(unknown design)".into())
}

fn absolute(base: &Path, p: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    }
}

/// `runs/flow/<name>` for the name in `runs/flow/latest`.
fn latest_run(project: &Project) -> Result<PathBuf> {
    let base = project.runs_dir().join(rundir::OP);
    let name = std::fs::read_to_string(base.join("latest")).with_context(
        || "there is no flow run yet; run `indie flow` first or pass the run directory",
    )?;
    Ok(base.join(name.trim()))
}
