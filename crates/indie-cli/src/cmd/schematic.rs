//! `indie schematic`: RTL-level netlist (adders, muxes, registers as single cells) for the
//! schematic viewer, with source locations. With `--json` it prints the run record; the netlist
//! is `schematic.json` in the run directory.

use anyhow::Result;
use indie_core::Workspace;

use super::{Ctx, run_operation};

/// Write a coarse-grained Yosys netlist of the design, before synthesis.
#[derive(clap::Args)]
pub struct Args {}

pub fn run(ctx: &Ctx, _args: &Args) -> Result<bool> {
    run_operation(ctx, Workspace::schematic)
}
