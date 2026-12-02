//! `indie formal`: SymbiYosys bounded model checking, proofs and cover.

use anyhow::Result;
use indie_core::Workspace;
use indie_core::formal::FormalOptions;
use indie_project::FormalMode;

use super::{Ctx, cancel_on_ctrl_c};

#[derive(clap::Args)]
pub struct Args {
    /// Run only these tasks: bmc, prove, cover (repeat or comma-separate). Default: the
    /// `[formal] mode` of indie.toml.
    #[arg(short, long, value_delimiter = ',', value_parser = parse_mode)]
    mode: Vec<FormalMode>,
    /// Steps to check (overrides `[formal] depth`).
    #[arg(short, long)]
    depth: Option<u32>,
    /// SBY engine line, e.g. "smtbmc z3" or "abc pdr" (overrides `[formal] engine`).
    #[arg(short, long)]
    engine: Option<String>,
}

fn parse_mode(s: &str) -> Result<FormalMode, String> {
    match s {
        "bmc" => Ok(FormalMode::Bmc),
        "prove" => Ok(FormalMode::Prove),
        "cover" => Ok(FormalMode::Cover),
        other => Err(format!("unknown mode '{other}' (use bmc, prove or cover)")),
    }
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let ws = Workspace::open(&ctx.dir)?;
    let opts = FormalOptions {
        modes: (!args.mode.is_empty()).then(|| args.mode.clone()),
        depth: args.depth,
        engine: args.engine.clone(),
    };
    let cancel = cancel_on_ctrl_c();
    let record = ws.formal_with(&opts, cancel, &|e| ctx.printer.event(e))?;
    ctx.printer.record(&ws.project, &record);
    Ok(record.ok)
}
