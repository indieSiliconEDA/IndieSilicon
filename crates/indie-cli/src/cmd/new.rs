//! `indie new`

use std::path::PathBuf;

use anyhow::Result;
use indie_project::templates;

use super::Ctx;

#[derive(clap::Args)]
pub struct Args {
    /// Directory to create.
    path: PathBuf,
    /// Template name (see `indie templates`).
    #[arg(short, long, default_value = "counter")]
    template: String,
    /// Project name (defaults to the directory name).
    #[arg(long)]
    name: Option<String>,
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let dir = ctx.dir.join(&args.path);
    let name = match &args.name {
        Some(n) => n.clone(),
        None => dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "project".into()),
    };
    templates::create(&dir, &name, &args.template)?;
    ctx.printer.created(&dir, &name, &args.template);
    Ok(true)
}
