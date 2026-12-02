//! Provider-agnostic model interface. [`crate::claude::ClaudeProvider`] is the Anthropic
//! implementation; the trait lets tests (and later other models) plug in without touching the
//! orchestrator or the allowlist logic.

use async_trait::async_trait;
use indie_toolhost::ToolSpec;
use serde::Serialize;
use tokio::sync::mpsc;

use crate::message::Message;

#[derive(Debug, Clone)]
pub struct ProviderRequest {
    /// Static instructions. Kept free of per-question content so it caches.
    pub system_prompt: String,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSpec>,
    pub max_tokens: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopReason {
    EndTurn,
    ToolUse,
    MaxTokens,
    /// The model declined to continue (safety classifier).
    Refusal,
    Other(String),
}

/// Token accounting for one model call. Fields the API didn't report stay `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_creation_input_tokens: Option<u64>,
    pub cache_read_input_tokens: Option<u64>,
}

/// One piece of a streamed response, in the order the blocks appear.
#[derive(Debug, Clone, PartialEq)]
pub enum ProviderStreamEvent {
    TextDelta(String),
    /// A completed thinking block (emitted when the block closes).
    Thinking {
        thinking: String,
        signature: String,
    },
    RedactedThinking {
        data: String,
    },
    ToolUseStart {
        id: String,
        name: String,
    },
    /// Raw JSON-fragment delta for the open tool_use block; the orchestrator concatenates
    /// them and parses once the block closes.
    ToolUseInputDelta {
        partial_json: String,
    },
    ToolUseEnd,
    Usage(Usage),
    Stop(StopReason),
}

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("no API key configured for provider '{0}'")]
    MissingApiKey(String),
    /// The provider's settings are not allowed (e.g. a non-loopback local URL).
    #[error("{0}")]
    Config(String),
    #[error("request to provider failed: {0}")]
    Request(String),
    #[error("provider returned an error: {0}")]
    Api(String),
    #[error("failed to parse provider stream: {0}")]
    StreamParse(String),
}

#[async_trait]
pub trait Provider: Send + Sync {
    fn name(&self) -> &'static str;

    /// Streams one model turn. Events are pushed to `tx` as they arrive; the call resolves
    /// when the stream ends.
    async fn stream_message(
        &self,
        request: ProviderRequest,
        tx: mpsc::UnboundedSender<ProviderStreamEvent>,
    ) -> Result<(), ProviderError>;
}
