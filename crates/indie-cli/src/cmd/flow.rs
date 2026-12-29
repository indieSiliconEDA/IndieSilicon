//! `indie flow`: the RTL-to-GDS flow. For Fab PDKs it drives LibreLane through the shim
//! (`indie-flow::librelane`); the work lives in `indie-flow`, this file parses flags, picks the
//! pieces (PDK paths, Linux workdir) and prints. With `--json` it prints one `FlowEvent` per
//! line, the same events the shim and the app use.

use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::Result;
use indie_core::flowrun::{StepRange, flow_workdir_plan, prepare_flow_with, run_prepared};
use indie_flow::librelane::{LIBRELANE_VERSION, RamLevel, classic_steps, failure_diagnostic};
use indie_flow::orfs;
use indie_flow::{EngineKind, FlowEvent, FlowResult, StepState, explain, select_engine};
use indie_pdk::Catalog;
use indie_project::Project;
use serde_json::json;

use super::{Ctx, cancel_on_ctrl_c};

#[path = "flow_vars.rs"]
mod vars;

/// Run the RTL-to-GDS flow.
///
/// Fab PDKs (sky130A, gf180mcuD, ihp-sg13g2, ...) run through LibreLane inside the Linux
/// backend (the engine image or a WSL distro). Learning PDKs (asap7, nangate45, gt2n, osu025)
/// run through OpenROAD-flow-scripts (`synth floorplan place cts route finish`) and are never
/// manufacturable. The ORFS flow finds ORFS at `<PDK root>/orfs` or at `[flow.config] ORFS_DIR`.
#[derive(clap::Args)]
#[command(after_help = "Examples:\n  \
indie flow                          run every step\n  \
indie flow --to Floorplan           stop after the floorplan\n  \
indie flow --from cts               rerun from clock tree synthesis, reusing the last run\n  \
indie flow --skip KLayout.XOR       leave an optional step out\n  \
indie flow --list-steps             list the steps\n  \
indie flow --check-ram              compare the machine's memory with what the flow needs\n  \
indie --json flow --to Synthesis    one JSON event per line")]
pub struct Args {
    /// Stop after this step. Accepts the id (`OpenROAD.CTS`) or the part after the dot (`cts`).
    #[arg(long, value_name = "STEP")]
    to: Option<String>,
    /// Start at this step and reuse the results of the steps before it from an earlier run.
    #[arg(long, value_name = "STEP")]
    from: Option<String>,
    /// Leave an optional step out (repeatable). `--list-steps` marks the optional ones.
    #[arg(long, value_name = "STEP")]
    skip: Vec<String>,
    /// The earlier run to take the state from with `--from` (default: the latest flow run).
    #[arg(long, value_name = "RUN_DIR")]
    resume_from: Option<PathBuf>,
    /// List the steps of the flow and exit.
    #[arg(long)]
    list_steps: bool,
    /// Compare the Linux backend's memory with the flow's estimate and exit (status 1 when the
    /// run would probably run out of memory).
    #[arg(long)]
    check_ram: bool,
    /// Print which backend runs the flow and whether the project is mirrored onto the distro's
    /// own disk (and why), then exit. Starts nothing and copies nothing.
    #[arg(long)]
    dry_run: bool,
    /// Use PDKs that are already installed at this path in the Linux backend (for example
    /// /foss/pdks in IIC-OSIC-TOOLS) instead of the ones `indie pdk install` manages.
    #[arg(long, value_name = "DIR")]
    pdk_root: Option<String>,
    /// Execute a trusted project-local LibreLane Classic v2 JSON recipe.
    #[arg(long, value_name = "JSON", conflicts_with_all = ["from", "skip", "resume_from", "list_steps", "dry_run"])]
    recipe: Option<PathBuf>,
    /// Register steps from an explicitly approved project-local Python plugin.
    #[arg(long, requires_all = ["recipe", "plugin_sha256"])]
    plugin: Option<PathBuf>,
    /// SHA-256 of the reviewed plugin source.
    #[arg(long, requires = "plugin")]
    plugin_sha256: Option<String>,
    /// Print the tools' own output of every step.
    #[arg(short, long)]
    verbose: bool,
    #[command(subcommand)]
    sub: Option<Sub>,
}

#[derive(clap::Subcommand)]
enum Sub {
    Vars(vars::VarsArgs),
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    if let Some(Sub::Vars(a)) = &args.sub {
        return vars::run(ctx, a);
    }
    if args.list_steps {
        return list_steps(ctx);
    }
    let project = Project::discover(&ctx.dir)?;
    if args.dry_run {
        return dry_run(ctx, &project);
    }
    let cancel = cancel_on_ctrl_c();
    let setup = if let Some(recipe) = &args.recipe {
        indie_core::flowrun::prepare_recipe(
            &project,
            recipe,
            args.plugin.as_deref().zip(args.plugin_sha256.as_deref()),
            args.pdk_root.as_deref(),
            &cancel,
            !args.check_ram,
        )?
    } else {
        prepare_flow_with(
            &project,
            args.pdk_root.as_deref(),
            &Default::default(),
            &cancel,
            // --check-ram only reads the setup: do not copy the project into a WSL mirror for it.
            !args.check_ram,
        )?
    };
    if args.check_ram {
        if ctx.json {
            println!("{}", serde_json::to_string_pretty(&setup.ram)?);
        } else {
            print_ram(&setup.ram);
        }
        return Ok(setup.ram.level != RamLevel::Low);
    }
    if setup.ram.is_warning() {
        eprintln!("warning: {}", setup.ram.message);
    }
    let range = StepRange {
        from: args.from.clone(),
        to: args.to.clone(),
        skip: args.skip.clone(),
        resume_from: args.resume_from.clone(),
    };
    let printer = Progress::new(ctx, &project, args.verbose, setup.cfg.pdk_class.banner());
    let engine = setup.cfg.engine;
    let result = run_prepared(&project, setup, &range, &|e| printer.event(e), &cancel)?;
    if !ctx.json {
        print_summary(&project, &result, engine);
    }
    Ok(result.ok)
}

fn dry_run(ctx: &Ctx, project: &Project) -> Result<bool> {
    let plan = flow_workdir_plan(project, &indie_core::toolchain_for(project))?;
    if ctx.json {
        println!("{}", serde_json::to_string_pretty(&plan)?);
    } else {
        println!("backend:  {}", plan.backend);
        println!("project:  {} (as the backend sees it)", plan.project);
        println!(
            "workdir:  {} ({}; [backends.wsl] mirror = \"{}\")",
            plan.choice.strategy,
            plan.choice.reason,
            plan.mirror_setting.as_str()
        );
    }
    Ok(true)
}

/// True when the project in the working directory runs on the ORFS engine.
fn project_uses_orfs(ctx: &Ctx) -> bool {
    let engine = || {
        let project = Project::discover(&ctx.dir).ok()?;
        let pdk = Catalog::embedded()
            .find(&project.manifest.pdk.as_ref()?.name)
            .ok()?;
        let setting = project.manifest.flow.clone().unwrap_or_default().engine;
        select_engine(&setting, pdk).ok()
    };
    engine() == Some(EngineKind::Orfs)
}

fn list_steps(ctx: &Ctx) -> Result<bool> {
    if project_uses_orfs(ctx) {
        let steps = orfs::orfs_steps();
        if ctx.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "flow": "orfs",
                    "orfs_commit": orfs::ORFS_COMMIT,
                    "steps": steps,
                }))?
            );
        } else {
            println!(
                "OpenROAD-flow-scripts {} ({} steps)",
                &orfs::ORFS_COMMIT[..7],
                steps.len()
            );
            for (i, s) in steps.iter().enumerate() {
                println!("  {:>2}  {:<10} {}", i + 1, s.id, s.description);
            }
            println!(
                "
Use the id: `indie flow --from cts`."
            );
        }
        return Ok(true);
    }
    let steps = classic_steps();
    if ctx.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "flow": "librelane",
                "librelane": LIBRELANE_VERSION,
                "steps": steps,
            }))?
        );
    } else {
        println!(
            "LibreLane {LIBRELANE_VERSION}, Classic flow ({} steps)",
            steps.len()
        );
        for (i, s) in steps.iter().enumerate() {
            println!(
                "  {:>2}  {:<34} {:<9} {}",
                i + 1,
                s.id,
                if s.optional { "optional" } else { "" },
                s.name
            );
        }
        println!(
            "\nUse the id, or the part after the dot when it is unique: `indie flow --from cts`."
        );
    }
    Ok(true)
}

fn print_ram(a: &indie_flow::librelane::RamAssessment) {
    match &a.limit {
        Some(l) => println!(
            "memory of {}: {} MiB{}",
            l.backend,
            l.total_mb,
            l.wslconfig_mb
                .map(|c| format!(" (.wslconfig memory = {c} MiB)"))
                .unwrap_or_default()
        ),
        None => println!("memory of the Linux backend: unknown"),
    }
    println!(
        "this flow needs about {} MiB, {} MiB recommended ({})",
        a.estimate.minimum_mb, a.estimate.recommended_mb, a.estimate.basis
    );
    match a.level {
        RamLevel::Ok => println!("ok"),
        _ => println!("{}", a.message),
    }
}

/// Prints events as they arrive: JSON lines with `--json`, a step timeline otherwise.
struct Progress<'a> {
    json: bool,
    quiet: bool,
    verbose: bool,
    project: &'a Project,
    /// The PDK's banner (CLAUDE.md rule 5), shown with the header of the run.
    banner: Option<&'static str>,
    skipped: Mutex<usize>,
}

impl<'a> Progress<'a> {
    fn new(ctx: &Ctx, project: &'a Project, verbose: bool, banner: Option<&'static str>) -> Self {
        Self {
            json: ctx.json,
            quiet: ctx.quiet,
            verbose,
            project,
            banner,
            skipped: Mutex::new(0),
        }
    }

    fn event(&self, e: &FlowEvent) {
        if self.json {
            println!("{}", e.to_line());
            return;
        }
        match e {
            FlowEvent::FlowStarted {
                flow,
                run_dir,
                steps,
            } => {
                let name = if flow == "orfs" {
                    format!("OpenROAD-flow-scripts {}", &orfs::ORFS_COMMIT[..7])
                } else {
                    format!("LibreLane {LIBRELANE_VERSION}")
                };
                println!(
                    "{name}: {} steps -> {}",
                    steps.len(),
                    self.project.display_path(run_dir)
                );
                if let Some(b) = self.banner {
                    println!("{b}");
                }
            }
            FlowEvent::StepLog { line, .. } if self.verbose && !self.quiet => {
                println!("      {line}")
            }
            FlowEvent::StepFinished {
                id,
                state,
                duration_ms,
                ..
            } => match state {
                StepState::Skipped => *self.skipped.lock().unwrap() += 1,
                _ if self.quiet => {}
                _ => println!(
                    "  {:<6} {:<34} {:>7.1}s",
                    match state {
                        StepState::Ok => "ok",
                        StepState::Warn => "warn",
                        StepState::Fail => "FAIL",
                        _ => "",
                    },
                    id,
                    *duration_ms as f64 / 1000.0
                ),
            },
            _ => {}
        }
    }
}

fn print_summary(project: &Project, r: &FlowResult, engine: EngineKind) {
    println!();
    if let Some(step) = r.failed_step()
        && let Some(d) = failure_diagnostic(r)
    {
        println!("{} failed:", step.id);
        for line in d.message.lines() {
            println!("  {line}");
        }
        println!();
        // The flow's message plus the failed step's own log, never console output.
        let mut text = d.message.clone();
        for f in explain::step_log_files(&r.run_dir, &step.id) {
            if let Ok(s) = std::fs::read_to_string(f) {
                text.push('\n');
                text.push_str(&s);
            }
        }
        let known = explain::explain_for(engine, &text);
        if !known.is_empty() {
            print!("{}", explain::render(&known));
            println!();
        }
    }
    let m = &r.metrics;
    let rows: [(&str, Option<String>); 8] = [
        ("area", m.area_um2.map(|v| format!("{v:.0} um2"))),
        ("utilisation", m.util_pct.map(|v| format!("{v:.1} %"))),
        ("setup slack", m.wns_ns.map(|v| format!("{v:.3} ns"))),
        ("hold slack", m.whs_ns.map(|v| format!("{v:.3} ns"))),
        ("wirelength", m.wirelength_um.map(|v| format!("{v:.0} um"))),
        ("router DRC", m.drc_count.map(|v| v.to_string())),
        ("power", m.power_mw.map(|v| format!("{v:.3} mW"))),
        ("IR drop", m.ir_drop_mv.map(|v| format!("{v:.3} mV"))),
    ];
    for (k, v) in rows {
        if let Some(v) = v {
            println!("  {k:<12} {v}");
        }
    }
    for kind in ["gds", "metrics"] {
        for p in r.artifacts_of(kind).iter().rev().take(1) {
            println!("  {kind:<12} {}", project.display_path(p));
        }
    }
    let state = if r.cancelled {
        "cancelled"
    } else if r.ok {
        "ok"
    } else {
        "FAILED"
    };
    println!(
        "\nflow {state}: {}  ({:.1}s, {})",
        r.summary,
        r.duration_ms as f64 / 1000.0,
        project.display_path(&r.run_dir)
    );
}
