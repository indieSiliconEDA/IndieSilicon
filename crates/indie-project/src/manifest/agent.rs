//! `[agent]`: AI agent settings (model, limits). Owner: 1A-agent.
//!
//! Every field is optional; an absent value means "use the built-in default" (resolved in
//! `indie-agent`, where the `INDIE_MODEL` environment override is also applied).

use serde::{Deserialize, Serialize};

/// Which model backend answers. A typo is a parse error, so a misspelt `"local"` can never
/// fall back to the cloud provider.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AgentProvider {
    #[default]
    Claude,
    /// A model on this machine behind an OpenAI-compatible API (Ollama, llama.cpp).
    Local,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct AgentSection {
    /// `"claude"` (default) or `"local"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<AgentProvider>,
    /// Local server, default `http://127.0.0.1:11434` (Ollama). Env: `INDIE_LOCAL_BASE_URL`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_base_url: Option<String>,
    /// Local model name, e.g. `"qwen2.5-coder:3b"`. Env: `INDIE_LOCAL_MODEL`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_model: Option<String>,
    /// Context window (tokens) requested from Ollama, default 16384. Env: `INDIE_LOCAL_NUM_CTX`.
    /// Ollama's `/v1` endpoint cannot set it, so it is only used with the native `/api/chat`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_num_ctx: Option<u32>,
    /// Allow a local base URL that is not loopback. Off by default so code cannot leave the
    /// machine by accident.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_remote: Option<bool>,
    /// Model ID, e.g. `"claude-opus-5-5"`. Overridden by the `INDIE_MODEL` environment variable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Maximum model calls (tool-use round trips) in one question.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_iterations: Option<u32>,
    /// `max_tokens` for each model response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    /// Flow runs `explore_config` may start in one agent session. Default 0: the tool is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explore_max_runs: Option<u32>,
    /// Flow runs `run_flow` may start in one agent session (default 5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_max_runs: Option<u32>,
    /// Seconds after which a flow run started by the agent is cancelled (default 3600).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_timeout_s: Option<u32>,
    /// Add retrieved documentation excerpts to the agent's context (the guide). Default: on for
    /// the local provider, off for Claude.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guide: Option<bool>,
    /// `indie build`: most pipeline step runs (default 30).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autopilot_max_steps: Option<u32>,
    /// `indie build`: model repair rounds per failing step (default 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autopilot_max_repairs: Option<u32>,
    /// `indie build`: minutes the model calls may take in total (default 20; flow time is not counted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autopilot_max_minutes: Option<u32>,
    /// `indie build`: tokens (input plus output) the model calls may use in total (default 400000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autopilot_max_tokens: Option<u64>,
    /// `indie build`: run formal verification. Default: only when the RTL has assertions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autopilot_formal: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_fields_are_optional_and_unknown_keys_fail() {
        let s: AgentSection = toml::from_str("").unwrap();
        assert_eq!(s, AgentSection::default());
        let s: AgentSection = toml::from_str(
            "model = \"m\"\nmax_iterations = 5\nmax_output_tokens = 1000
explore_max_runs = 4
flow_max_runs = 2
flow_timeout_s = 60
provider = \"local\"
local_base_url = \"http://127.0.0.1:8080\"
local_model = \"qwen2.5-coder:3b\"
allow_remote = true
autopilot_max_steps = 9
autopilot_max_repairs = 2
autopilot_max_minutes = 5
autopilot_max_tokens = 1000
autopilot_formal = true",
        )
        .unwrap();
        assert_eq!(
            (
                s.autopilot_max_steps,
                s.autopilot_max_repairs,
                s.autopilot_max_minutes
            ),
            (Some(9), Some(2), Some(5))
        );
        assert_eq!(
            (s.autopilot_max_tokens, s.autopilot_formal),
            (Some(1000), Some(true))
        );
        assert_eq!(s.provider, Some(AgentProvider::Local));
        assert_eq!(s.local_model.as_deref(), Some("qwen2.5-coder:3b"));
        assert_eq!(s.allow_remote, Some(true));
        assert!(toml::from_str::<AgentSection>("provider = \"locl\"").is_err());
        assert_eq!(s.model.as_deref(), Some("m"));
        assert_eq!(s.max_iterations, Some(5));
        assert_eq!(s.max_output_tokens, Some(1000));
        assert_eq!(
            (s.explore_max_runs, s.flow_max_runs, s.flow_timeout_s),
            (Some(4), Some(2), Some(60))
        );
        assert!(toml::from_str::<AgentSection>("modle = \"x\"").is_err());
    }

    #[test]
    fn manifest_accepts_an_agent_section() {
        let m: crate::Manifest = toml::from_str(
            "[project]\nname = \"x\"\ntop = \"x\"\n[agent]\nmodel = \"claude-opus-5-5\"\n",
        )
        .unwrap();
        assert_eq!(m.agent.unwrap().model.as_deref(), Some("claude-opus-5-5"));
    }
}
