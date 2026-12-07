//! Local model manager (Q1): find Ollama and its models, suggest a size, pull a model when the user
//! says so, fix the context window, and point a project at its own endpoint.
//!
//! Everything here is plain functions and serializable structs; the CLI and (later) the desktop app
//! are thin clients. Nothing is downloaded, installed or created unless a caller passes the explicit
//! request (`pull` with an accepted licence, `prepare`). Only loopback servers are contacted, using
//! the same rule as `LocalProvider` (`LocalConfig::checked_base`).

use std::path::{Path, PathBuf};
use std::time::Duration;

pub mod catalog;
pub mod config;
pub mod hardware;
pub mod pull;
pub mod status;

#[cfg(test)]
mod testutil;

pub use catalog::{Catalog, CatalogModel, LicenceClass};
pub use hardware::{Hardware, Recommendation, probe_hardware, recommend};
pub use indie_agent::LocalConfig;
pub use pull::{PrepareResult, PullEvent, PullResult, prepare, pull};
pub use status::{
    ContextInfo, MIN_CONTEXT, StartResult, State, Status, StatusEnv, manifest_path, start_ollama,
    status,
};

/// No redirects (a loopback server must not bounce a request elsewhere); timeouts guard connect and
/// idle gaps only, so a long download is not cut off.
pub(crate) fn http(read: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .read_timeout(read)
        .build()
        .unwrap_or_default()
}

/// The server address, with the "never allow a remote server" rule applied: the manager only
/// changes things on this machine, so `allow_remote` is ignored.
pub(crate) fn local_base(cfg: &LocalConfig) -> Result<String, String> {
    LocalConfig {
        allow_remote: false,
        ..cfg.clone()
    }
    .checked_base()
}

/// The effective local-model settings for a project directory (environment, then `[agent]`, then
/// defaults) and the project's `indie.toml` when there is one.
pub fn project_config(dir: &Path) -> (LocalConfig, Option<PathBuf>) {
    match indie_project::Project::discover(dir) {
        Ok(p) => (
            LocalConfig::from_env(p.manifest.agent.as_ref()),
            Some(p.root().join(indie_project::MANIFEST_FILE)),
        ),
        Err(_) => (LocalConfig::from_env(None), None),
    }
}
