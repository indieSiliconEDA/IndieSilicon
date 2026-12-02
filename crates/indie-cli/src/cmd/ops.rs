//! `indie lint`, `indie sim`, `indie synth`

use anyhow::Result;
use indie_core::Workspace;
use indie_core::sim::{SimOptions, coverage_table};

use super::{Ctx, cancel_on_ctrl_c, run_operation};

#[derive(clap::Args)]
pub struct LintArgs {}

#[derive(clap::Args)]
pub struct SimArgs {
    /// Collect line and toggle coverage (Verilator only; overrides `[sim] coverage`).
    #[arg(long)]
    pub coverage: bool,
}

#[derive(clap::Args)]
pub struct SynthArgs {}

pub fn lint(ctx: &Ctx, _args: &LintArgs) -> Result<bool> {
    run_operation(ctx, Workspace::lint)
}

pub fn sim(ctx: &Ctx, args: &SimArgs) -> Result<bool> {
    let ws = Workspace::open(&ctx.dir)?;
    let opts = SimOptions {
        coverage: args.coverage.then_some(true),
    };
    let cancel = cancel_on_ctrl_c();
    let record = ws.sim_with(opts, cancel, &|e| ctx.printer.event(e))?;
    ctx.printer.record(&ws.project, &record);
    if !ctx.json
        && let Some(table) = coverage_table(&ws.project, &record)
    {
        println!(
            "
{table}"
        );
    }
    Ok(record.ok)
}

pub fn synth(ctx: &Ctx, _args: &SynthArgs) -> Result<bool> {
    run_operation(ctx, Workspace::synth)
}
