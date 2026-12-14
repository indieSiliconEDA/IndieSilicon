//! `indie`: the IndieSilicon command-line interface. A thin client over `indie-core`.
//! Each subcommand lives in its own file under `cmd/` (docs/agents/README.md).

mod cmd;
mod output;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

use crate::cmd::Ctx;
use crate::output::Printer;

#[derive(Parser)]
#[command(
    name = "indie",
    version,
    about = "Chip design for everyone: open-source design from RTL to GDS"
)]
struct Cli {
    /// Run as if started in this directory.
    #[arg(short = 'C', long = "dir", global = true, default_value = ".")]
    dir: PathBuf,
    /// Print a machine-readable JSON result instead of human output.
    #[arg(long, global = true)]
    json: bool,
    /// Don't stream tool output; print only diagnostics and the summary.
    #[arg(short, long, global = true)]
    quiet: bool,
    #[command(subcommand)]
    command: cmd::Command,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let ctx = Ctx {
        // `-C /home/me/chip` names a project inside the WSL engine; Windows opens it through \\wsl.localhost.
        dir: PathBuf::from(indie_exec::wsl::normalize_project_input(
            &cli.dir.to_string_lossy(),
        )),
        json: cli.json,
        quiet: cli.quiet,
        printer: Printer::new(cli.json, cli.quiet),
    };
    // Ok(true) = success (0), Ok(false) = the operation ran but failed (1), Err = error (2).
    match cmd::run(&ctx, &cli.command) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            ctx.printer.error(&e);
            ExitCode::from(2)
        }
    }
}
