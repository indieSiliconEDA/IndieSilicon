//! `indie templates`

use anyhow::Result;

use super::Ctx;

#[derive(clap::Args)]
pub struct Args {}

pub fn run(ctx: &Ctx, _args: &Args) -> Result<bool> {
    ctx.printer.templates(indie_project::templates::TEMPLATES);
    Ok(true)
}
