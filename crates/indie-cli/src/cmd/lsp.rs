//! `indie lsp`: slang-server behind a stdio language server that speaks host paths.
//!
//! Point any editor's LSP client at `indie lsp` (run it in the project directory, or pass
//! `-C <dir>`). stdout carries the protocol, so nothing else is ever printed there; slang's
//! own log goes to stderr.

use std::sync::Arc;

use anyhow::Result;
use indie_core::Workspace;
use indie_lsp::{BridgeOptions, ConfigOutcome, LspBridge};

use super::{Ctx, cancel_on_ctrl_c};

#[derive(clap::Args)]
pub struct Args {
    /// Don't write `.slang/local/` configuration from indie.toml.
    #[arg(long)]
    no_config: bool,
    /// Print the slang-server configuration generated from indie.toml and exit
    /// (with `--json`: as JSON).
    #[arg(long)]
    print_config: bool,
    /// Don't forward slang-server's log to stderr.
    #[arg(long)]
    no_server_log: bool,
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let ws = Workspace::open(&ctx.dir)?;
    if args.print_config {
        let cfg = indie_lsp::config::generate(&ws.project)?;
        if ctx.json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "file_list_path": indie_lsp::config::FILE_LIST,
                    "file_list": cfg.file_list,
                    "server_json_path": indie_lsp::config::SERVER_JSON,
                    "server_json": serde_json::from_str::<serde_json::Value>(&cfg.server_json)?,
                })
            );
        } else {
            println!("# {}\n{}", indie_lsp::config::FILE_LIST, cfg.file_list);
            println!("# {}\n{}", indie_lsp::config::SERVER_JSON, cfg.server_json);
        }
        return Ok(true);
    }

    let mut opts = BridgeOptions {
        write_config: !args.no_config,
        cancel: cancel_on_ctrl_c(),
        ..BridgeOptions::default()
    };
    if !args.no_server_log {
        opts.stderr_sink = Some(Arc::new(|line| eprintln!("{line}")));
    }
    let bridge = Arc::new(LspBridge::start_with(&ws, opts)?);
    if let Some(ConfigOutcome::UserConfigKept(p)) = bridge.config_outcome() {
        eprintln!(
            "indie lsp: {} is yours; leaving it alone, so indie.toml sources are not applied",
            p.display()
        );
    }
    let served = indie_lsp::serve(bridge.clone(), std::io::stdin(), std::io::stdout().lock());
    bridge.shutdown();
    served?;
    Ok(true)
}
