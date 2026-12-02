//! `indie tapeout <shuttle>`: the shuttle's own harness and precheck, then a local package.
//! The work is in `indie-tapeout`; this file wires the Linux backend and prints.
//!
//! There is no option that skips or overrides the gate (CLAUDE.md rule 5). Nothing is
//! submitted: no login, no upload.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use clap::Parser;
use indie_exec::{CancelToken, ResolvedTool, Toolchain};
use indie_pdk::{Catalog, OpenOptions, Pdk, PdkManager};
use indie_project::Project;
use indie_tapeout::pipeline::{Options, default_out_dir, tapeout};
use indie_tapeout::shuttle::{Env, StepOutput, ToolStep, all, by_id};
use indie_tapeout::tools::{self, ToolSpec};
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

    let env = BackendEnv {
        ctx,
        project: &project,
        pdk: &pdk,
        toolchain: Arc::new(indie_core::toolchain_for(&project)),
        cancel: cancel_on_ctrl_c(),
        pdk_root_arg: args.pdk_root.clone(),
        pdk_root: RefCell::new(None),
        verbose: args.verbose,
    };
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

/// The shuttles' view of this machine: the Linux backend, the PDK root, `indie flow`.
struct BackendEnv<'a> {
    ctx: &'a Ctx,
    project: &'a Project,
    pdk: &'a Pdk,
    toolchain: Arc<Toolchain>,
    cancel: CancelToken,
    pdk_root_arg: Option<String>,
    pdk_root: RefCell<Option<String>>,
    verbose: bool,
}

impl Env for BackendEnv<'_> {
    fn run(&self, step: &ToolStep) -> Result<StepOutput> {
        let ll = self
            .toolchain
            .resolve("librelane")
            .context("the Linux backend (engine image or WSL) is not available; the shuttles' tools run there")?;
        let tool = ResolvedTool {
            name: "env".into(),
            program: "/usr/bin/env".into(),
            backend: ll.backend.clone(),
        };
        let tail = Mutex::new(VecDeque::<String>::new());
        let json = self.ctx.json;
        let verbose = self.verbose;
        let out = tool
            .run(&step.args, &step.cwd, None, &self.cancel, &|_, line| {
                if verbose && !json {
                    println!("      {line}");
                }
                let mut t = tail.lock().unwrap();
                if t.len() == 12 {
                    t.pop_front();
                }
                t.push_back(line.to_string());
            })
            .map_err(|e| anyhow!("{e}"))?;
        if out.cancelled {
            bail!("cancelled");
        }
        Ok(StepOutput {
            code: out.exit_code,
            tail: tail
                .into_inner()
                .unwrap()
                .into_iter()
                .collect::<Vec<_>>()
                .join("\n"),
        })
    }

    fn tool_dir(&self, spec: &ToolSpec) -> Result<PathBuf> {
        match spec.git_dir {
            Some(dir) => tools::ensure_git(spec, &self.project.root().join(dir)),
            None => tools::ensure(spec, &tools::cache_dir(self.project.root()), &|u| {
                tools::http_get(u, Duration::from_secs(120), 200 << 20)
            }),
        }
    }

    fn pdk_root(&self) -> Result<String> {
        if let Some(r) = &self.pdk_root_arg {
            return Ok(r.clone());
        }
        if let Some(r) = self.pdk_root.borrow().as_ref() {
            return Ok(r.clone());
        }
        let ll = self.toolchain.resolve("librelane")?;
        let opts = OpenOptions {
            backend: Some(ll.backend.kind()),
            docker_dir: None,
        };
        let lib = self
            .project
            .manifest
            .pdk
            .as_ref()
            .and_then(|p| p.std_cell_lib.clone())
            .unwrap_or_else(|| self.pdk.default_std_cell_lib.clone());
        let root = PdkManager::open(&self.toolchain, &opts)?
            .paths(&self.pdk.name, Some(&lib), &self.cancel)?
            .root;
        *self.pdk_root.borrow_mut() = Some(root.clone());
        Ok(root)
    }

    fn run_indie_flow(&self) -> Result<PathBuf> {
        let mut argv = vec!["flow".to_string()];
        if let Some(root) = &self.pdk_root_arg {
            argv.extend(["--pdk-root".into(), root.clone()]);
        }
        let flow = FlowOnly::try_parse_from(argv)?.args;
        if !super::flow::run(self.ctx, &flow)? {
            bail!("indie flow failed; fix it and run again (or use --package-only on a clean run)");
        }
        let base = self.project.runs_dir().join(indie_flow::rundir::OP);
        let name =
            std::fs::read_to_string(base.join("latest")).context("reading runs/flow/latest")?;
        Ok(base.join(name.trim()))
    }
}
