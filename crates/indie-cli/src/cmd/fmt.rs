//! `indie fmt [files] [--check]`: Verible's `verible-verilog-format`, in place or check mode.

use std::path::PathBuf;

use anyhow::Result;
use indie_core::{Severity, Workspace};
use indie_lsp::fmt::{FileStatus, FmtOptions, FmtReport, default_files, expand_args, format_files};

use super::{Ctx, cancel_on_ctrl_c};

#[derive(clap::Args)]
pub struct Args {
    /// Files or directories to format. Default: the project's rtl and testbench sources.
    files: Vec<PathBuf>,
    /// Don't write; exit 1 when any file needs formatting.
    #[arg(long)]
    check: bool,
    /// Extra flags for verible-verilog-format, after `--` (e.g. `-- --indentation_spaces=2`).
    #[arg(last = true)]
    verible_args: Vec<String>,
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let ws = Workspace::open(&ctx.dir)?;
    let files = if args.files.is_empty() {
        default_files(&ws)?
    } else {
        // Relative paths mean relative to the directory `indie` was started in or `-C`.
        expand_args(&ctx.dir, &args.files)?
    };
    anyhow::ensure!(
        !files.is_empty(),
        "no Verilog/SystemVerilog files to format"
    );
    let opts = FmtOptions {
        check: args.check,
        extra_args: args.verible_args.clone(),
        cancel: cancel_on_ctrl_c(),
    };
    let report = format_files(&ws, &files, &opts)?;
    if ctx.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print_report(&ws, &report, ctx.quiet);
    }
    Ok(report.ok)
}

fn print_report(ws: &Workspace, r: &FmtReport, quiet: bool) {
    for f in &r.files {
        let label = match f.status {
            FileStatus::Unchanged => continue,
            FileStatus::Formatted => "formatted",
            FileStatus::WouldReformat => "would reformat",
            FileStatus::Error => continue, // shown as a diagnostic below
        };
        if !quiet {
            println!("{label} {}", ws.project.display_path(&f.path));
        }
    }
    for d in &r.diagnostics {
        let loc = match (&d.file, d.line, d.column) {
            (Some(f), Some(l), Some(c)) => format!("{}:{l}:{c}: ", ws.project.display_path(f)),
            (Some(f), Some(l), None) => format!("{}:{l}: ", ws.project.display_path(f)),
            (Some(f), None, _) => format!("{}: ", ws.project.display_path(f)),
            _ => String::new(),
        };
        let level = match d.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note => "note",
        };
        println!("{loc}{level}: {}", d.message);
    }
    println!("fmt {}: {}", if r.ok { "ok" } else { "FAILED" }, r.summary);
}
