//! Resolved agent settings: built-in defaults, overridden by `[agent]` in `indie.toml`, and
//! the model additionally by the `INDIE_MODEL` environment variable.

use indie_project::{AgentProvider, AgentSection};

use crate::claude::DEFAULT_MODEL;
use crate::local::LocalConfig;

pub const MODEL_ENV: &str = "INDIE_MODEL";
pub const DEFAULT_MAX_ITERATIONS: u32 = 25;
/// Per-response cap. Room for a whole-file `propose_edit` plus reasoning.
pub const DEFAULT_MAX_OUTPUT_TOKENS: u32 = 16_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSettings {
    pub provider: AgentProvider,
    /// The Claude model. The local model is in [`Self::local`].
    pub model: String,
    pub local: LocalConfig,
    pub max_iterations: u32,
    pub max_output_tokens: u32,
}

impl Default for AgentSettings {
    fn default() -> Self {
        Self {
            provider: AgentProvider::default(),
            model: DEFAULT_MODEL.to_string(),
            local: LocalConfig::default(),
            max_iterations: DEFAULT_MAX_ITERATIONS,
            max_output_tokens: DEFAULT_MAX_OUTPUT_TOKENS,
        }
    }
}

impl AgentSettings {
    /// Precedence for the model: `INDIE_MODEL` (passed as `env_model`), then `[agent] model`,
    /// then the default. Blank values are ignored. Limits are clamped to at least 1 / 256.
    pub fn resolve(section: Option<&AgentSection>, env_model: Option<&str>) -> Self {
        let d = Self::default();
        let nonblank = |s: &str| {
            let s = s.trim();
            (!s.is_empty()).then(|| s.to_string())
        };
        let model = env_model
            .and_then(nonblank)
            .or_else(|| section.and_then(|s| s.model.as_deref()).and_then(nonblank))
            .unwrap_or(d.model);
        Self {
            provider: section.and_then(|s| s.provider).unwrap_or_default(),
            model,
            local: LocalConfig::resolve(section, None, None),
            max_iterations: section
                .and_then(|s| s.max_iterations)
                .unwrap_or(d.max_iterations)
                .max(1),
            max_output_tokens: section
                .and_then(|s| s.max_output_tokens)
                .unwrap_or(d.max_output_tokens)
                .max(256),
        }
    }

    /// Like [`Self::resolve`], reading `INDIE_MODEL`, `INDIE_LOCAL_BASE_URL` and
    /// `INDIE_LOCAL_MODEL` from the process environment.
    pub fn from_env(section: Option<&AgentSection>) -> Self {
        let mut s = Self::resolve(section, std::env::var(MODEL_ENV).ok().as_deref());
        s.local = LocalConfig::from_env(section);
        s
    }

    /// The model that answers, for display: the local one when `provider = "local"`.
    pub fn active_model(&self) -> &str {
        match self.provider {
            AgentProvider::Claude => &self.model,
            AgentProvider::Local => &self.local.model,
        }
    }

    /// Where the answers come from, for display: `claude`, `local` for a server on this computer,
    /// or the host of a remote OpenAI-compatible server (`integrate.api.nvidia.com`).
    pub fn provider_label(&self) -> String {
        match self.provider {
            AgentProvider::Claude => "claude".into(),
            AgentProvider::Local => self.local.remote_host().unwrap_or_else(|| "local".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_provider_label_names_a_remote_server_by_its_host() {
        let mut s = super::AgentSettings {
            provider: indie_project::AgentProvider::Local,
            ..Default::default()
        };
        assert_eq!(s.provider_label(), "local");
        s.local.base_url = "https://integrate.api.nvidia.com/v1".into();
        assert_eq!(s.provider_label(), "integrate.api.nvidia.com");
        s.provider = indie_project::AgentProvider::Claude;
        assert_eq!(s.provider_label(), "claude");
    }

    use super::*;

    fn section(model: Option<&str>) -> AgentSection {
        AgentSection {
            model: model.map(str::to_string),
            max_iterations: Some(0),
            max_output_tokens: Some(10),
            ..Default::default()
        }
    }

    #[test]
    fn defaults() {
        let s = AgentSettings::resolve(None, None);
        assert_eq!(s.model, "claude-sonnet-5-5");
        assert_eq!(s.max_iterations, 25);
        assert_eq!(s.max_output_tokens, 16_000);
    }

    #[test]
    fn precedence_env_then_manifest_then_default_and_clamping() {
        let m = section(Some("claude-opus-5-5"));
        assert_eq!(
            AgentSettings::resolve(Some(&m), None).model,
            "claude-opus-5-5"
        );
        assert_eq!(
            AgentSettings::resolve(Some(&m), Some("claude-haiku-5-5")).model,
            "claude-haiku-5-5"
        );
        assert_eq!(
            AgentSettings::resolve(Some(&m), Some("  ")).model,
            "claude-opus-5-5"
        );
        let s = AgentSettings::resolve(Some(&m), None);
        assert_eq!((s.max_iterations, s.max_output_tokens), (1, 256));
    }
}
