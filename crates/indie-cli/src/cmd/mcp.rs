//! `indie mcp`: serves this project's tools to an MCP client over stdio (ADR-006, ADR-011).
//!
//! stdout carries protocol frames only; everything else goes to stderr. The tools are the
//! same ones `indie ask` gives the built-in agent. There is no `--json` switch because the
//! output is always JSON-RPC.

use std::io;
use std::sync::Arc;

use anyhow::{Context, Result};
use indie_core::Workspace;
use indie_core::toolhost::IndieToolHost;
use indie_toolhost::ToolHost;

use super::Ctx;

#[derive(clap::Args)]
pub struct Args {
    #[arg(long, value_enum, default_value = "legacy")]
    profile: Profile,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Profile {
    Legacy,
    Pd,
    Debug,
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    // Open first: a bad project path is reported on stderr before any frame is written.
    let ws = Arc::new(Workspace::open(&ctx.dir)?);
    eprintln!(
        "indie mcp: serving {} over stdio",
        ws.project.root().display()
    );
    let host = IndieToolHost::shared(ws);
    let host: Arc<dyn ToolHost> = Arc::new(match args.profile {
        Profile::Legacy => host,
        Profile::Pd => host.with_physical_profile(),
        Profile::Debug => host.with_debug_profile(),
    });
    let stdin = io::stdin().lock();
    indie_mcp::serve(host, stdin, io::stdout()).context("MCP server I/O failed")?;
    Ok(true)
}
