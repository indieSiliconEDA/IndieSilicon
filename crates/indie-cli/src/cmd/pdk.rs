//! `indie pdk`: list, inspect, install, verify and remove PDKs in the Linux backend (WSL
//! distro, engine container, or a Linux host). The work lives in `indie-pdk`; this file only
//! parses flags and prints.

use std::io::IsTerminal;
use std::path::PathBuf;

use anyhow::Result;
use clap::{Subcommand, ValueEnum};
use indie_core::{CancelToken, Toolchain};
use indie_pdk::{
    BackendKind, Catalog, InstallOptions, InstallReport, OpenOptions, PdkError, PdkEvent,
    PdkManager, PdkStatus, render,
};
use serde_json::json;

use super::{Ctx, cancel_on_ctrl_c};

/// Manage PDKs (downloaded on demand into the Linux backend, never bundled).
///
/// PDKs live in the Linux side's own file system: an ext4 path in the WSL distro, or a host
/// directory mounted at /pdks in the engine container. Set INDIE_PDK_STORE to move them.
#[derive(clap::Args)]
#[command(after_help = "Examples:\n  \
indie pdk list\n  \
indie pdk info icsprout55\n  \
indie pdk install sky130A --lean\n  \
indie pdk verify sky130A\n  \
indie pdk use gf180mcuD\n  \
indie --json pdk paths sky130A")]
pub struct Args {
    #[command(subcommand)]
    command: Cmd,
    /// Linux backend to use (default: native Linux, then WSL, then Docker).
    #[arg(long, global = true, value_enum, value_name = "BACKEND")]
    backend: Option<BackendArg>,
    /// Docker only: host directory mounted at /pdks (default: <tools dir>/pdks, or INDIE_PDK_DIR).
    #[arg(long, global = true, value_name = "DIR")]
    docker_dir: Option<PathBuf>,
}

#[derive(Clone, Copy, ValueEnum)]
enum BackendArg {
    Native,
    Wsl,
    Docker,
}

#[derive(Subcommand)]
enum Cmd {
    /// List the PDKs with class, flow, size and whether they are installed.
    List {
        /// Don't look at the Linux backend (show the catalogue only).
        #[arg(long)]
        offline: bool,
    },
    /// Show a PDK's class, pins, licence and restrictions.
    Info {
        name: String,
        /// Don't look at the Linux backend (show the catalogue only).
        #[arg(long)]
        offline: bool,
    },
    /// Download and install a PDK. Safe to run again: it resumes.
    Install {
        name: String,
        /// Install only ciel's default libraries (sky130 without sky130_fd_sc_hs).
        #[arg(long)]
        lean: bool,
        /// Run the installer even when the PDK already verifies.
        #[arg(long)]
        force: bool,
        /// Don't check free disk space first.
        #[arg(long)]
        skip_space_check: bool,
    },
    /// Check an installed PDK against its pinned commits and hashes.
    Verify {
        name: String,
        /// Also require the optional libraries of the full install.
        #[arg(long)]
        full: bool,
    },
    /// Delete an installed PDK.
    Remove { name: String },
    /// Set the project's PDK (`[pdk] name` in indie.toml); comments are kept.
    Use { name: String },
    /// Show the Liberty, LEF, tech LEF and GDS files a flow would use.
    Paths {
        name: String,
        /// Standard cell library (default: the PDK's default).
        #[arg(long, value_name = "LIB")]
        lib: Option<String>,
    },
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let open = OpenOptions {
        backend: args.backend.map(|b| match b {
            BackendArg::Native => BackendKind::Native,
            BackendArg::Wsl => BackendKind::Wsl,
            BackendArg::Docker => BackendKind::Docker,
        }),
        docker_dir: args.docker_dir.clone(),
    };
    let cancel = cancel_on_ctrl_c();
    match &args.command {
        Cmd::List { offline } => list(ctx, &open, *offline, &cancel),
        Cmd::Info { name, offline } => info(ctx, &open, name, *offline, &cancel),
        Cmd::Install {
            name,
            lean,
            force,
            skip_space_check,
        } => {
            let m = manager(ctx, &open)?;
            let opts = InstallOptions {
                lean: *lean,
                force: *force,
                skip_space_check: *skip_space_check,
            };
            let progress = Progress::new(ctx);
            let result = m.install(name, &opts, &cancel, &|e| progress.event(e));
            install_result(ctx, &m, name, result)
        }
        Cmd::Verify { name, full } => verify(ctx, &open, name, *full, &cancel),
        Cmd::Use { name } => {
            let project = indie_project::Project::discover(&ctx.dir)?;
            let set = indie_core::pdk::set_project_pdk(project.root(), name)?;
            if ctx.json {
                println!("{}", json!({ "ok": true, "pdk": set }));
            } else {
                println!("The project now uses {set} (indie.toml [pdk]).");
            }
            Ok(true)
        }
        Cmd::Remove { name } => {
            let m = manager(ctx, &open)?;
            let r = m.remove(name, &cancel)?;
            if ctx.json {
                println!("{}", json!({ "ok": true, "removed": r }));
            } else {
                println!("Removed {} ({} path(s)).", r.pdk, r.removed.len());
                if r.removed_shared {
                    println!("Removed the shared OpenROAD-flow-scripts checkout too.");
                }
            }
            Ok(true)
        }
        Cmd::Paths { name, lib } => {
            let m = manager(ctx, &open)?;
            let p = m.paths(name, lib.as_deref(), &cancel)?;
            if ctx.json {
                println!("{}", json!({ "ok": true, "paths": p }));
            } else {
                println!("{} (std cells: {})", p.pdk, p.std_cell_lib);
                println!("  PDK_ROOT  {}", p.root);
                println!("  dir       {}", p.dir);
                for (corner, files) in &p.liberty {
                    for f in files {
                        println!("  liberty ({corner})  {f}");
                    }
                }
                for (kind, files) in [
                    ("lef", &p.lef),
                    ("tech lef", &p.tech_lef),
                    ("gds", &p.gds),
                    ("verilog", &p.verilog),
                ] {
                    for f in files {
                        println!("  {kind:<8}  {f}");
                    }
                }
            }
            Ok(true)
        }
    }
}

/// The Linux backend for PDK work, from the project's toolchain when there is a project.
fn manager(ctx: &Ctx, open: &OpenOptions) -> Result<PdkManager> {
    let toolchain = match indie_project::Project::discover(&ctx.dir) {
        Ok(p) => indie_core::toolchain_for(&p),
        Err(_) => Toolchain::detect(Default::default()),
    };
    Ok(PdkManager::open(&toolchain, open)?)
}

fn verify(
    ctx: &Ctx,
    open: &OpenOptions,
    name: &str,
    full: bool,
    cancel: &CancelToken,
) -> Result<bool> {
    let m = manager(ctx, open)?;
    let v = m.verify(name, full, cancel)?;
    if ctx.json {
        println!("{}", json!({ "ok": v.ok, "verify": v }));
        return Ok(v.ok);
    }
    println!("{}: {}", v.pdk, if v.ok { "verified" } else { "FAILED" });
    for c in &v.checks {
        println!(
            "  [{}] {}: {}",
            if c.ok { "ok" } else { "!!" },
            c.name,
            c.detail
        );
    }
    if !v.extra_libraries.is_empty() {
        println!(
            "  optional libraries present: {}",
            v.extra_libraries.join(", ")
        );
    }
    if !v.ok {
        if v.checks
            .first()
            .is_some_and(|c| c.name == "installed" && !c.ok)
        {
            println!("Run `indie pdk install {}` to install it.", v.pdk);
        } else {
            println!("Run `indie pdk install {} --force` to repair it.", v.pdk);
        }
    }
    Ok(v.ok)
}

fn list(ctx: &Ctx, open: &OpenOptions, offline: bool, cancel: &CancelToken) -> Result<bool> {
    let (rows, backend, note) = if offline {
        (offline_rows(), None, None)
    } else {
        match manager(ctx, open) {
            Ok(m) => match m.list(cancel) {
                Ok(rows) => (rows, Some(m.backend_label()), None),
                Err(e) => (offline_rows(), Some(m.backend_label()), Some(e.to_string())),
            },
            Err(e) => (offline_rows(), None, Some(format!("{e:#}"))),
        }
    };
    if ctx.json {
        println!(
            "{}",
            json!({ "ok": true, "backend": backend, "note": note, "pdks": rows })
        );
    } else {
        print!("{}", render::list_text(&rows));
        if let Some(b) = &backend {
            println!("\nbackend: {b}");
        }
        if let Some(n) = &note {
            println!("\nnote: installed status unknown ({n})");
        }
    }
    Ok(true)
}

fn offline_rows() -> Vec<PdkStatus> {
    indie_pdk::manager::status_list(Catalog::embedded(), None)
}

fn info(
    ctx: &Ctx,
    open: &OpenOptions,
    name: &str,
    offline: bool,
    cancel: &CancelToken,
) -> Result<bool> {
    let cat = Catalog::embedded();
    let pdk = cat.find(name)?;
    // The installed state is a nicety; the catalogue answer never needs a backend.
    let installed = (!offline)
        .then(|| manager(ctx, open).ok())
        .flatten()
        .and_then(|m| m.list(cancel).ok())
        .and_then(|rows| rows.into_iter().find(|r| r.name == pdk.name))
        .and_then(|r| r.installed);
    if ctx.json {
        println!(
            "{}",
            json!({
                "ok": true,
                "pdk": pdk,
                "manufacturable": pdk.is_manufacturable(),
                "class_label": pdk.class.label(),
                "banner": pdk.class.banner(),
                "installed": installed,
            })
        );
    } else {
        print!("{}", render::info_text(pdk, cat));
        match installed {
            Some(true) => println!("\ninstalled: yes (indie pdk verify {})", pdk.name),
            Some(false) => println!("\ninstalled: no (indie pdk install {})", pdk.name),
            None => println!("\ninstalled: unknown (no Linux backend reachable)"),
        }
    }
    Ok(true)
}

fn install_result(
    ctx: &Ctx,
    m: &PdkManager,
    name: &str,
    result: Result<InstallReport, PdkError>,
) -> Result<bool> {
    let r = result?;
    let pdk = m.catalog().find(name)?;
    if ctx.json {
        println!("{}", json!({ "ok": true, "install": r }));
        return Ok(true);
    }
    if r.already_installed {
        println!(
            "{} is already installed and verified in {} (use --force to reinstall).",
            r.pdk, r.backend
        );
    } else {
        println!(
            "Installed {} in {} ({:.1}s{}).",
            r.pdk,
            r.backend,
            r.elapsed_ms as f64 / 1000.0,
            r.disk_kib
                .map_or(String::new(), |k| format!(", {} on disk", human_kib(k)))
        );
    }
    println!("PDK_ROOT={}", r.pdk_root);
    if r.lean && !r.lean_applied {
        println!(
            "Note: {} has no optional libraries, so --lean changed nothing.",
            r.pdk
        );
    }
    if let Some(banner) = pdk.class.banner() {
        println!("{banner}.");
    }
    if pdk.license.commercial_use == "no" {
        for restriction in &pdk.license.restrictions {
            println!("Restriction: {restriction}");
        }
    }
    Ok(true)
}

fn human_kib(k: u64) -> String {
    let gib = k as f64 / 1_048_576.0;
    if gib >= 1.0 {
        format!("{gib:.1} GiB")
    } else {
        format!("{:.0} MiB", k as f64 / 1024.0)
    }
}

/// Progress on stderr: phase titles, then the installer's own output lines.
struct Progress {
    enabled: bool,
    color: bool,
}

impl Progress {
    fn new(ctx: &Ctx) -> Self {
        Self {
            enabled: !ctx.json && !ctx.quiet,
            color: std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none(),
        }
    }

    fn event(&self, e: &PdkEvent) {
        if !self.enabled {
            return;
        }
        match e {
            PdkEvent::Step { title } => eprintln!("==> {title}"),
            PdkEvent::Line { text, .. } => {
                // Download bars redraw with carriage returns; keep the last frame.
                let text = text.trim_end();
                let text = text.rsplit('\r').next().unwrap_or(text);
                if self.color {
                    eprintln!("\x1b[2m    {text}\x1b[0m");
                } else {
                    eprintln!("    {text}");
                }
            }
        }
    }
}
