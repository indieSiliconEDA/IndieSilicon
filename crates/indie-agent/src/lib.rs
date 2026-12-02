//! Agent orchestrator: model providers and the tool-use loop over a `ToolHost` (ADR-005).
//! Ported from FPGA Pilot's `core/agent`.
//!
//! - [`Orchestrator`] runs the loop and executes tools only through
//!   `indie_toolhost::call_allowlisted`. It never writes files: edits come back as
//!   proposals for the client to show and apply.
//! - [`ClaudeProvider`] streams from the Anthropic Messages API; [`LocalProvider`] from a model
//!   on this machine (Ollama, llama.cpp) over the OpenAI-compatible chat API.
//! - [`keys`] holds BYOK key storage (OS keychain behind a trait), [`context`] packs the latest
//!   run results for failure questions, and [`config`] resolves `[agent]` / `INDIE_MODEL`.

pub mod autopilot;
pub mod claude;
pub mod config;
pub mod context;
pub mod edits;
pub mod eval;
pub mod guide;
pub mod keys;
pub mod local;
mod message;
mod orchestrator;
pub mod prompt;
mod provider;
#[cfg(any(test, feature = "test-util"))]
pub mod testing;

pub use claude::{ClaudeProvider, DEFAULT_MODEL};
pub use config::AgentSettings;
pub use local::{LocalConfig, LocalProvider, Probe, ProbeStatus};
pub use message::{ContentBlock, Message, Role};
pub use orchestrator::{AgentEvent, Orchestrator, OrchestratorConfig, OrchestratorError};
pub use provider::{
    Provider, ProviderError, ProviderRequest, ProviderStreamEvent, StopReason, Usage,
};
