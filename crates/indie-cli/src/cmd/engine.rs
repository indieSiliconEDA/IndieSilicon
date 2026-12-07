//! `indie engine`: the Linux side of the toolchain (WSL2, the engine rootfs, the engine
//! Docker image) and the data the uninstaller may remove. The work is in
//! `indie_setup::engine`; the desktop app's first-run wizard calls the same functions.

use std::path::PathBuf;

use anyhow::{Result, bail};
use clap::Subcommand;
use indie_exec::runner::SystemRunner;
use indie_setup::engine::{self, EngineKind};
use serde_json::json;

use super::{Ctx, cancel_on_ctrl_c};

/// Manage the engine: WSL2, the engine distro or Docker image, rollback, uninstall data.
///
/// Importing creates a WSL distro named indie-engine-<version>; an older engine is kept for
/// `rollback`. Projects are never touched.
#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    command: Cmd,
    /// Tools directory (default: INDIE_TOOLS_DIR, else the per-user data folder).
    #[arg(long, global = true, value_name = "DIR")]
    tools_dir: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show WSL2 status and the current and previous engine.
    Status,
    /// Turn on WSL2 (`wsl --install --no-distribution`). Windows needs a restart afterwards.
    WslEnable {
        /// Confirm: this changes Windows features and asks for a restart.
        #[arg(long)]
        yes: bool,
    },
    /// Import an engine rootfs (.tar.gz from engine/export-wsl.sh) as a WSL2 distro.
    Import {
        rootfs: PathBuf,
        /// Version label; the distro is named indie-engine-<version>.
        #[arg(long)]
        version: String,
    },
    /// Pull the engine Docker image (pinned by tag or digest).
    Pull { image: String },
    /// Switch back to the previous engine (twice undoes it).
    Rollback,
    /// List, or with --yes remove, what the uninstaller offers: tools, PDKs, engine distros, images.
    UninstallData {
        /// Remove the downloaded tool bundles.
        #[arg(long)]
        tools: bool,
        /// Remove the recorded engine WSL distros.
        #[arg(long)]
        wsl: bool,
        /// Remove the recorded engine Docker images.
        #[arg(long)]
        docker: bool,
        /// Remove the PDKs downloaded for the Docker engine.
        #[arg(long)]
        pdks: bool,
        /// Do it. Without this the plan is only printed.
        #[arg(long)]
        yes: bool,
    },
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let tools = match &args.tools_dir {
        Some(d) => d.clone(),
        None => match indie_exec::native::default_tools_dir() {
            Some(d) => d,
            None => bail!("no tools directory: set INDIE_TOOLS_DIR or --tools-dir"),
        },
    };
    let os = std::env::consts::OS;
    let runner = SystemRunner;
    let cancel = cancel_on_ctrl_c();
    match &args.command {
        Cmd::Status => {
            let wsl = engine::wsl_state(&runner, os);
            let rec = engine::load_record(&tools);
            if ctx.json {
                println!(
                    "{}",
                    json!({ "ok": true, "wsl": wsl, "engine": rec, "tools_dir": tools })
                );
            } else {
                println!("WSL2: {wsl:?}");
                for (label, e) in [("current", &rec.current), ("previous", &rec.previous)] {
                    match e {
                        Some(e) => println!("{label}: {} {} ({:?})", e.name, e.version, e.kind),
                        None => println!("{label}: none"),
                    }
                }
            }
            Ok(true)
        }
        Cmd::WslEnable { yes } => {
            if !yes {
                bail!("this turns on Windows features and needs a restart; run again with --yes");
            }
            let o = engine::wsl_enable(&runner, &cancel)?;
            if ctx.json {
                println!("{}", json!({ "ok": o.ok, "result": o }));
            } else {
                println!("{}", o.output);
                if o.needs_admin {
                    println!("Run this command again from an administrator terminal.");
                }
                if o.needs_reboot {
                    println!("Restart Windows to finish. Then run `indie engine status`.");
                }
            }
            Ok(o.ok)
        }
        Cmd::Import { rootfs, version } => {
            let r = engine::import_wsl(&runner, &tools, rootfs, version, &cancel)?;
            report(ctx, "imported", &r)
        }
        Cmd::Pull { image } => {
            let r = engine::pull_docker(&runner, &tools, image, &cancel)?;
            report(ctx, "pulled", &r)
        }
        Cmd::Rollback => {
            let e = engine::rollback(&runner, &tools)?;
            if ctx.json {
                println!("{}", json!({ "ok": true, "current": e }));
            } else {
                println!("Rolled back to {} ({}).", e.name, e.version);
                if e.kind == EngineKind::Wsl {
                    println!(
                        "Set the WSL distro to {} in Settings or INDIE_WSL_DISTRO.",
                        e.name
                    );
                } else {
                    println!(
                        "Set INDIE_DOCKER_IMAGE or [backends.docker] image to {}.",
                        e.name
                    );
                }
            }
            Ok(true)
        }
        Cmd::UninstallData {
            tools: t,
            wsl,
            docker,
            pdks,
            yes,
        } => {
            let plan = engine::plan(&tools);
            let chosen: Vec<String> = plan
                .iter()
                .filter(|i| {
                    (*t && i.id == "tools")
                        || (*wsl && i.id.starts_with("wsl:"))
                        || (*docker && i.id.starts_with("docker:"))
                        || (*pdks && i.id == "pdks")
                })
                .map(|i| i.id.clone())
                .collect();
            if !yes {
                if ctx.json {
                    println!("{}", json!({ "ok": true, "plan": plan }));
                } else if plan.is_empty() {
                    println!("Nothing to remove. Projects are never removed.");
                } else {
                    for i in &plan {
                        println!("{}  {}  ({})", i.id, i.label, i.detail);
                    }
                    println!(
                        "Choose with --tools, --pdks, --wsl, --docker and add --yes. Projects are never removed."
                    );
                }
                return Ok(true);
            }
            let out = engine::apply(&runner, &tools, &chosen);
            let ok = out.iter().all(|o| o.ok);
            if ctx.json {
                println!("{}", json!({ "ok": ok, "outcomes": out }));
            } else {
                for o in &out {
                    println!(
                        "{} {}: {}",
                        if o.ok { "ok " } else { "ERR" },
                        o.id,
                        o.message
                    );
                }
            }
            Ok(ok)
        }
    }
}

fn report(ctx: &Ctx, verb: &str, r: &engine::ChangeReport) -> Result<bool> {
    if ctx.json {
        println!("{}", json!({ "ok": true, "result": r }));
    } else {
        println!(
            "Engine {} {verb}. The previous engine is kept for `indie engine rollback`.",
            r.engine.name
        );
        if let Some(d) = &r.dropped {
            println!(
                "{} is no longer current or previous; remove it with `indie engine uninstall-data`.",
                d.name
            );
        }
    }
    Ok(true)
}
