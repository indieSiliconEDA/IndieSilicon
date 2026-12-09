//! `indie tapeout <shuttle>`: the shuttle's own harness and precheck, then a local package.
//! The work is in `indie-tapeout`; this file wires the Linux backend and prints.
//!
//! There is no option that skips or overrides the gate (CLAUDE.md rule 5). Nothing is
//! submitted: no login, no upload.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use clap::Parser;
use indie_core::tapeout::BackendEnv;
use indie_pdk::Catalog;
use indie_project::Project;
use indie_tapeout::pipeline::{Options, default_out_dir, tapeout};
use indie_tapeout::shuttle::{all, by_id};
use indie_tapeout::tools;
use indie_tapeout::{Refusal, info};
use serde_json::json;

use super::{Ctx, cancel_on_ctrl_c};

/// Build a local shuttle package: the shuttle's own flow and precheck, then a zip.
///
/// Refuses Learning PDKs and any run that is not signoff-clean with a passing shuttle precheck.
/// There is no override. Nothing is submitted or uploaded: you do that yourself, from the
/// checklist in the package. Shuttles: tinytapeout, waferspace-gf180, ihp.
#[derive(clap::Args)]
#[command(after_help = "Examples:\n  \
indie tapeout --list                      shuttles, their PDKs and the info feed\n  \
indie tapeout tinytapeout --checklist     what is left to do by hand\n  \
indie tapeout tinytapeout                 harness, precheck, package\n  \
indie tapeout ihp --package-only          package the latest run (gate and precheck still run)")]
pub struct Args {
    /// The shuttle: tinytapeout, waferspace-gf180 or ihp.
    shuttle: Option<String>,
    /// Skip the shuttle's flow and package an existing run. The PDK check, the signoff gate and
    /// the precheck still run.
    #[arg(long)]
    package_only: bool,
    /// With --package-only: the run directory to package (default: the shuttle's own location).
    #[arg(long, value_name = "RUN_DIR", requires = "package_only")]
    run: Option<PathBuf>,
    /// Where to write the package (default: runs/tapeout/<timestamp>).
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,
    /// wafer.space slot: 1x1, 0p5x1, 1x0p5 or 0p5x0p5.
    #[arg(long, default_value = "1x1", value_name = "SLOT")]
    slot: String,
    /// PDK root inside the Linux backend instead of the managed PDKs. Tiny Tapeout's LibreLane fetches
    /// the PDK version it pins into this directory, so for tinytapeout it must be writable (for
    /// example /work/.indie/tapeout/pdks, inside the project); wafer.space and IHP can use /foss/pdks.
    #[arg(long, value_name = "DIR")]
    pdk_root: Option<String>,
    /// List the shuttles with their deadlines and prices, and exit.
    #[arg(long)]
    list: bool,
    /// Print the shuttle's checklist and exit.
    #[arg(long)]
    checklist: bool,
    /// An https URL of a shuttle-info JSON feed (plain GET, nothing about you is sent). Falls
    /// back to the bundled data.
    #[arg(long, value_name = "URL")]
    info_feed: Option<String>,
    /// Print the tools' output.
    #[arg(short, long)]
    verbose: bool,
    /// Tiny Tapeout: put the design into its shape (a tt_um_ wrapper on its pins, info.yaml,
    /// git) and print the files. Nothing is written without --apply.
    #[arg(long)]
    prepare: bool,
    /// With --prepare: the GitHub repository (https://github.com/<you>/<repo>) the commit names
    /// as origin. Default: the project's origin.
    #[arg(long, value_name = "URL", requires = "prepare")]
    remote: Option<String>,
    /// With --prepare: write the files, then git init (if needed) and commit. Never pushes.
    #[arg(long, requires = "prepare")]
    apply: bool,
}

#[derive(Parser)]
struct FlowOnly {
    #[command(flatten)]
    args: super::flow::Args,
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let load_info = || {
        info::load(args.info_feed.as_deref(), &|u| {
            tools::http_get(u, Duration::from_secs(5), 1 << 20)
        })
    };
    if args.list {
        return list(ctx, &load_info());
    }
    let shuttle = by_id(args.shuttle.as_deref().ok_or_else(|| {
        anyhow!("name a shuttle (tinytapeout, waferspace-gf180, ihp) or pass --list")
    })?)?;
    if args.checklist {
        let c = shuttle.checklist();
        if ctx.json {
            println!("{}", serde_json::to_string_pretty(&c)?);
        } else {
            print!("{}", c.to_markdown());
        }
        return Ok(true);
    }

    let project = Project::discover(&ctx.dir)?;
    let pdk_name = project
        .manifest
        .pdk
        .as_ref()
        .map(|p| p.name.clone())
        .ok_or_else(|| anyhow!("indie.toml needs a [pdk] section (name = \"sky130A\")"))?;
    let pdk = Catalog::embedded().find(&pdk_name)?.clone();
    // Rule 5: a PDK that cannot be manufactured sees the refusal and nothing else (no shuttle
    // info, no network).
    if let Err(r) = indie_tapeout::gate::admit(shuttle, &pdk) {
        return Ok(print_refusal(ctx, &r));
    }
    if args.prepare {
        return prepare(ctx, args, shuttle.id());
    }
    let info = load_info();
    let out_dir = args
        .out
        .as_ref()
        .map(|p| {
            if p.is_absolute() {
                p.clone()
            } else {
                ctx.dir.join(p)
            }
        })
        .unwrap_or_else(|| default_out_dir(&project));
    let opts = Options {
        package_only: args.package_only,
        run_dir: args.run.as_ref().map(|p| {
            if p.is_absolute() {
                p.clone()
            } else {
                ctx.dir.join(p)
            }
        }),
        out_dir,
        slot: args.slot.clone(),
    };

    let verbose = args.verbose && !ctx.json;
    let line = move |l: &str| {
        if verbose {
            println!("      {l}");
        }
    };
    let flow = || -> Result<PathBuf> {
        let mut argv = vec!["flow".to_string()];
        if let Some(root) = &args.pdk_root {
            argv.extend(["--pdk-root".into(), root.clone()]);
        }
        let flow = FlowOnly::try_parse_from(argv)?.args;
        if !super::flow::run(ctx, &flow)? {
            bail!("indie flow failed; fix it and run again (or use --package-only on a clean run)");
        }
        indie_core::flowrun::latest_flow_run(&project)
    };
    let env = BackendEnv::new(
        &project,
        &pdk,
        Arc::new(indie_core::toolchain_for(&project)),
        cancel_on_ctrl_c(),
        args.pdk_root.clone(),
        &line,
        Some(&flow),
    );
    let progress = |m: &str| {
        if ctx.json {
            println!("{}", json!({"event": "tapeout_step", "message": m}));
        } else if !ctx.quiet {
            println!("== {m}");
        }
    };

    if !ctx.json
        && let Some(s) = info.for_shuttle(shuttle.id())
    {
        println!(
            "{} ({}, last updated {}):",
            s.name, info.source, info.feed.last_updated
        );
        for r in &s.runs {
            println!(
                "  {}: deadline {}{}",
                r.name,
                r.deadline.as_deref().unwrap_or("unknown"),
                if r.confirmed {
                    ""
                } else {
                    " (not confirmed: check the shuttle's site)"
                }
            );
        }
        if let Some(w) = &info.warning {
            eprintln!("warning: {w}");
        }
    }

    match tapeout(shuttle, &project, &pdk, &opts, &env, &progress) {
        Ok(out) => {
            if ctx.json {
                println!(
                    "{}",
                    json!({"event": "tapeout_done", "ok": true, "outcome": out})
                );
            } else {
                println!("\npackage: {}", out.package.display());
                println!("signoff: ready. precheck: {}", out.precheck.summary);
                println!(
                    "{} files, manifest.json lists their sha256. Nothing has been submitted.\nNext: work through CHECKLIST.md in the package (`indie tapeout {} --checklist` prints it).",
                    out.manifest.files.len(),
                    shuttle.id()
                );
            }
            Ok(true)
        }
        Err(e) => match e.downcast::<Refusal>() {
            Ok(r) => Ok(print_refusal(ctx, &r)),
            Err(e) => Err(e),
        },
    }
}

/// Prints a refusal; always `false` (exit 1).
fn print_refusal(ctx: &Ctx, r: &Refusal) -> bool {
    if ctx.json {
        println!(
            "{}",
            json!({"event": "tapeout_refused", "ok": false, "stage": r.stage, "reasons": r.reasons})
        );
    } else {
        println!("REFUSED at {}:", r.stage);
        for reason in &r.reasons {
            println!("  - {reason}");
        }
        println!("There is no override. Fix the reasons and run again.");
    }
    false
}

fn list(ctx: &Ctx, info: &info::Loaded) -> Result<bool> {
    if ctx.json {
        let shuttles: Vec<_> = all()
            .iter()
            .map(|s| json!({"id": s.id(), "title": s.title(), "pdks": s.supported_pdks(), "templates": s.supported_pdks().iter().filter_map(|p| s.template(p)).collect::<Vec<_>>()}))
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({"shuttles": shuttles, "info": info}))?
        );
        return Ok(true);
    }
    println!(
        "Shuttle info: {}, last updated {}",
        info.source, info.feed.last_updated
    );
    if let Some(w) = &info.warning {
        println!("warning: {w}");
    }
    for s in all() {
        println!(
            "\n{:<18} {}  (PDKs: {})",
            s.id(),
            s.title(),
            s.supported_pdks().join(", ")
        );
        if let Some(i) = info.for_shuttle(s.id()) {
            println!("  site: {}   submit: {}", i.url, i.submit_url);
            for r in &i.runs {
                println!(
                    "  {}: deadline {}; price {}{}",
                    r.name,
                    r.deadline.as_deref().unwrap_or("unknown"),
                    r.price.as_deref().unwrap_or("unknown"),
                    if r.confirmed { "" } else { " [not confirmed]" }
                );
            }
        }
    }
    Ok(true)
}

/// `--prepare`: the proposals, printed; written and committed with `--apply`.
fn prepare(ctx: &Ctx, args: &Args, shuttle: &str) -> Result<bool> {
    if shuttle != "tinytapeout" {
        bail!("--prepare is for tinytapeout");
    }
    let ws = indie_core::Workspace::open(&ctx.dir)?;
    let p = indie_core::tapeout::prepare::prepare(
        &ws,
        args.remote.as_deref(),
        cancel_on_ctrl_c(),
        &|_| {},
    )?;
    let message = if args.apply {
        Some(indie_core::tapeout::prepare::apply(ws.project.root(), &p)?)
    } else {
        None
    };
    if ctx.json {
        println!(
            "{}",
            json!({"event": "tapeout_prepared", "prepared": p, "committed": message})
        );
        return Ok(true);
    }
    if p.already {
        println!("{} is already in Tiny Tapeout's shape.", p.name);
    } else {
        println!("Tiny Tapeout top: {}", p.name);
        for l in &p.mapping {
            println!("  {l}");
        }
    }
    for e in &p.edits {
        println!("\n{}: {}\n{}", e.path, e.rationale, e.unified_diff);
    }
    match message {
        Some(m) => println!(
            "Written and committed (\"{m}\"), origin {}. Nothing was pushed.\nNext: indie tapeout tinytapeout",
            p.remote
        ),
        None => println!(
            "Nothing written. Run again with --apply to write these files and commit them."
        ),
    }
    Ok(true)
}
