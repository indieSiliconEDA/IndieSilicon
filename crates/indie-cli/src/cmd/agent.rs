//! `indie agent probe`: is the local model server up, does it have the model, can the model call
//! tools? The logic is `LocalProvider::probe` in `indie-agent`; this only prints it.

use anyhow::Result;
use clap::Subcommand;
use indie_agent::{AgentSettings, LocalProvider};
use indie_core::Workspace;

use super::Ctx;

#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Check the local model server (Ollama or another OpenAI-compatible server).
    Probe {
        /// Server address (overrides `INDIE_LOCAL_BASE_URL` and `[agent] local_base_url`).
        #[arg(long)]
        base_url: Option<String>,
        /// Model name (overrides `INDIE_LOCAL_MODEL` and `[agent] local_model`).
        #[arg(long)]
        model: Option<String>,
    },
}

pub fn run(ctx: &Ctx, args: &Args) -> Result<bool> {
    let Action::Probe { base_url, model } = &args.action;
    // Outside a project the defaults and the environment still apply.
    let ws = Workspace::open(&ctx.dir).ok();
    let mut cfg =
        AgentSettings::from_env(ws.as_ref().and_then(|w| w.project.manifest.agent.as_ref())).local;
    if let Some(b) = base_url.as_deref().filter(|b| !b.trim().is_empty()) {
        cfg.base_url = b.trim().to_string();
    }
    if let Some(m) = model.as_deref().filter(|m| !m.trim().is_empty()) {
        cfg.model = m.trim().to_string();
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let probe = rt.block_on(LocalProvider::probe(&cfg));
    if ctx.json {
        println!("{}", serde_json::to_string(&probe)?);
    } else {
        println!("{}", probe.message);
        if !probe.models.is_empty() {
            println!("Models at {}: {}", probe.base_url, probe.models.join(", "));
        }
    }
    Ok(probe.ready)
}
