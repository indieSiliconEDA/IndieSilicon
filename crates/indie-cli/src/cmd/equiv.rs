//! `indie equiv`: prove the synthesized netlist equivalent to the RTL with EQY.

use anyhow::Result;
use indie_core::Workspace;

use super::{Ctx, run_operation};

/// Settings come from `[equiv]` in indie.toml (gate, strategy, depth, timeout_s).
#[derive(clap::Args)]
pub struct Args {}

pub fn run(ctx: &Ctx, _args: &Args) -> Result<bool> {
    run_operation(ctx, Workspace::equiv)
}
