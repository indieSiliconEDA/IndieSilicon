//! `indie diagnostics`: a zip for bug reports. The work is in `indie_core::diagnostics`.

use std::path::PathBuf;

use anyhow::Result;
use indie_core::diagnostics::{self, Options, Redactor};
use indie_core::{Toolchain, doctor, toolchain_for};
use indie_exec::runner::SystemRunner;

use super::Ctx;

/// Collect versions, doctor output, WSL status, disk and RAM and recent logs into a zip.
///
/// Personal data (home paths, user and machine name, e-mail addresses, API tokens) is
/// replaced. Nothing is sent anywhere. Project sources are left out unless you ask.
#[derive(clap::Args)]
pub struct Args {
    /// Where to write the zip (default: indie-diagnostics-<time>.zip in the current folder).
    #[arg(long, value_name = "FILE")]
    out: Option<PathBuf>,
    /// Also include indie.toml, the sources and the latest run records of the project.
    #[arg(long)]
    include_sources: bool,
    /// Folder with log files to include (the newest few).
    #[arg(long, value_name = "DIR")]
    logs_dir: Option<PathBuf>,
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let project = indie_project::Project::discover(&ctx.dir).ok();
    let toolchain = match &project {
        Some(p) => toolchain_for(p),
        None => Toolchain::detect(Default::default()),
    };
    let report = doctor::run(&toolchain);
    let opts = Options {
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        os: std::env::consts::OS.to_string(),
        logs_dir: args.logs_dir.clone(),
        project: project.as_ref().map(|p| p.root().to_path_buf()),
        include_sources: args.include_sources,
        tools_dir: indie_exec::native::default_tools_dir(),
        extra: Vec::new(),
    };
    let out = args.out.clone().unwrap_or_else(|| {
        ctx.dir.join(format!(
            "indie-diagnostics-{}.zip",
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        ))
    });
    let s = diagnostics::create(
        &opts,
        &SystemRunner,
        Some(&report),
        &Redactor::from_env(),
        &out,
    )?;
    if ctx.json {
        println!("{}", serde_json::json!({ "ok": true, "diagnostics": s }));
    } else {
        println!(
            "Wrote {} ({} bytes, {} files).",
            s.path.display(),
            s.bytes,
            s.entries.len()
        );
        println!(
            "Sources included: {}",
            if s.sources_included { "yes" } else { "no" }
        );
        println!("Look through the files before you attach the zip to a bug report.");
    }
    Ok(true)
}
