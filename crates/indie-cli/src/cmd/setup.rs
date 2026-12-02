//! `indie setup`: install, inspect, roll back and remove managed tool bundles.

use std::io::{IsTerminal, Write};
use std::path::PathBuf;

use anyhow::Result;
use indie_setup::{DEFAULT_BUNDLE, InstallOptions, Installer, Progress, eqy_prerequisites};
use serde_json::json;

use super::{Ctx, cancel_on_ctrl_c};

#[derive(clap::Args)]
pub struct Args {
    /// Which bundle to manage.
    #[arg(long, default_value = DEFAULT_BUNDLE)]
    bundle: String,
    /// Reinstall even if the pinned version is already active.
    #[arg(long)]
    force: bool,
    /// Switch back to the previously installed version.
    #[arg(long, conflicts_with_all = ["status", "remove", "force", "archive"])]
    rollback: bool,
    /// Show the installed version and its size.
    #[arg(long, conflicts_with_all = ["remove", "force", "archive"])]
    status: bool,
    /// Delete every installed version of the bundle.
    #[arg(long, conflicts_with_all = ["force", "archive"])]
    remove: bool,
    /// Tools directory (default: INDIE_TOOLS_DIR, else %LOCALAPPDATA%\indie or
    /// ~/.local/share/indie).
    #[arg(long, value_name = "DIR")]
    tools_dir: Option<PathBuf>,
    /// Install from a local archive instead of downloading. It must still match the
    /// pinned SHA-256.
    #[arg(long, value_name = "FILE")]
    archive: Option<PathBuf>,
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let installer = match &args.tools_dir {
        Some(dir) => Installer::new(dir.clone()),
        None => Installer::with_default_dir()?,
    };
    if args.status {
        return status(ctx, &installer, &args.bundle);
    }
    if args.rollback {
        let info = installer.rollback(&args.bundle)?;
        if ctx.json {
            println!(
                "{}",
                json!({ "ok": true, "action": "rollback", "current": info })
            );
        } else {
            println!("Rolled back to {} ({})", info.name, info.path.display());
        }
        return Ok(true);
    }
    if args.remove {
        let freed = installer.remove(&args.bundle)?;
        if ctx.json {
            println!(
                "{}",
                json!({ "ok": true, "action": "remove", "freed_bytes": freed })
            );
        } else {
            println!("Removed {} (freed {})", args.bundle, human_bytes(freed));
        }
        return Ok(true);
    }

    let cancel = cancel_on_ctrl_c();
    let opts = InstallOptions {
        force: args.force,
        archive: args.archive.clone(),
        ..Default::default()
    };
    let mut meter = Meter::new(ctx);
    let report = installer.install(&args.bundle, &opts, &mut |p| meter.update(&p), &|| {
        cancel.is_cancelled()
    });
    meter.finish();
    let report = report?;
    // The Windows suite lacks make/bash/grep/awk, which EQY needs; say so after installing.
    let prereqs = eqy_prerequisites();
    if ctx.json {
        println!(
            "{}",
            json!({ "ok": true, "action": "install", "report": report, "prerequisites": { "eqy": prereqs } })
        );
    } else if report.already_installed {
        println!(
            "{} {} is already installed ({}). Use --force to reinstall.",
            report.bundle,
            report.version,
            human_bytes(report.size_bytes)
        );
    } else {
        println!(
            "Installed {} {} in {} ({}); download {:.1}s, verify {:.1}s, extract {:.1}s.",
            report.bundle,
            report.version,
            report.path.display(),
            human_bytes(report.size_bytes),
            report.download_ms as f64 / 1000.0,
            report.verify_ms as f64 / 1000.0,
            report.extract_ms as f64 / 1000.0,
        );
        println!("Run `indie doctor` to see the tools it provides.");
    }
    if !ctx.json && !prereqs.ok() {
        println!(
            "
Note: `indie equiv` (EQY) on native Windows also needs {} on PATH; the suite does not ship them.
{}",
            prereqs.missing().join(", "),
            prereqs.advice
        );
    }
    Ok(true)
}

fn status(ctx: &Ctx, installer: &Installer, bundle: &str) -> Result<bool> {
    let st = installer.status(bundle)?;
    if ctx.json {
        println!(
            "{}",
            json!({ "ok": true, "action": "status", "status": st })
        );
        return Ok(true);
    }
    println!("tools dir: {}", st.tools_dir.display());
    match &st.current {
        Some(c) => println!(
            "{bundle}: {} ({}, {}){}",
            c.version,
            c.path.display(),
            human_bytes(c.size_bytes),
            if st.up_to_date {
                String::new()
            } else {
                format!("; this indie pins {}, run `indie setup`", st.pinned_version)
            }
        ),
        None => println!(
            "{bundle}: not installed (this indie pins {}); run `indie setup`",
            st.pinned_version
        ),
    }
    if let Some(p) = &st.previous {
        println!("previous: {} ({})", p.version, human_bytes(p.size_bytes));
    }
    Ok(true)
}

fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

/// Prints progress to stderr: a live line on a terminal, a line per 10% otherwise.
struct Meter {
    enabled: bool,
    live: bool,
    phase: &'static str,
    last_bucket: u64,
    line_open: bool,
}

impl Meter {
    fn new(ctx: &Ctx) -> Self {
        Self {
            enabled: !ctx.json && !ctx.quiet,
            live: std::io::stderr().is_terminal(),
            phase: "",
            last_bucket: u64::MAX,
            line_open: false,
        }
    }

    fn update(&mut self, p: &Progress) {
        if !self.enabled {
            return;
        }
        let (phase, done, total) = match p {
            Progress::Downloading { done, total } => ("Downloading", *done, *total),
            Progress::Verifying { done, total } => ("Verifying", *done, Some(*total)),
            Progress::Extracting { done, total } => ("Extracting", *done, Some(*total)),
            Progress::Activating => {
                self.finish();
                eprintln!("Activating");
                return;
            }
        };
        if phase != self.phase {
            self.finish();
            self.phase = phase;
            self.last_bucket = u64::MAX;
        }
        let pct = total.filter(|t| *t > 0).map(|t| done * 100 / t);
        let bucket = if self.live {
            pct.unwrap_or(done / (8 << 20))
        } else {
            pct.map_or(done / (64 << 20), |p| p / 10)
        };
        if bucket == self.last_bucket {
            return;
        }
        self.last_bucket = bucket;
        let size = total.map_or(human_bytes(done), |t| {
            format!("{} / {}", human_bytes(done), human_bytes(t))
        });
        let pct = pct.map_or(String::new(), |p| format!("{p:>3}% "));
        if self.live {
            eprint!("\r{phase}: {pct}{size}    ");
            let _ = std::io::stderr().flush();
            self.line_open = true;
        } else {
            eprintln!("{phase}: {pct}{size}");
        }
    }

    fn finish(&mut self) {
        if self.line_open {
            eprintln!();
            self.line_open = false;
        }
    }
}
