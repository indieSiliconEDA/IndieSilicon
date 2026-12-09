//! `indie share`: prints the address of a prefilled GitHub Discussions post about the project
//! (ADR-022). Nothing is sent; open the address, edit the text, and post it yourself.

use anyhow::Result;
use indie_core::community::share_url;
use indie_core::summary::project_summary;
use indie_project::Project;

use super::Ctx;

/// Print the address of a prefilled "Show and tell" post about this project (nothing is sent).
#[derive(clap::Args)]
pub struct Args {}

pub fn run(ctx: &Ctx, _args: &Args) -> Result<bool> {
    let url = share_url(&project_summary(&Project::discover(&ctx.dir)?));
    if ctx.json {
        println!("{}", serde_json::json!({ "url": url }));
    } else {
        println!("{url}");
    }
    Ok(true)
}
