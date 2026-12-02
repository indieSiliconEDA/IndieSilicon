//! Calls the real Anthropic API. Ignored by default; needs `ANTHROPIC_API_KEY` and spends a few
//! tokens: `cargo test -p indie-agent -- --ignored`.

use indie_agent::keys::ApiKey;
use indie_agent::{
    ClaudeProvider, DEFAULT_MODEL, Message, Provider, ProviderRequest, ProviderStreamEvent,
    StopReason,
};
use indie_toolhost::{Effect, ToolSpec};
use serde_json::json;
use tokio::sync::mpsc;

#[tokio::test]
#[ignore = "needs ANTHROPIC_API_KEY and network"]
async fn streams_a_tool_call_from_the_real_api() {
    let Ok(key) = std::env::var("ANTHROPIC_API_KEY") else {
        panic!("ANTHROPIC_API_KEY is not set");
    };
    let provider = ClaudeProvider::new(ApiKey::new(key), DEFAULT_MODEL);
    let request = ProviderRequest {
        system_prompt: "You are a test. Always call the echo tool exactly once.".into(),
        messages: vec![Message::user_text("Echo the word hello.")],
        tools: vec![ToolSpec {
            name: "echo".into(),
            description: "Returns the given text.".into(),
            input_schema: json!({"type": "object", "properties": {"text": {"type": "string"}},
                                 "required": ["text"], "additionalProperties": false}),
            effect: Effect::ReadOnly,
        }],
        max_tokens: 2000,
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    provider.stream_message(request, tx).await.unwrap();
    let mut saw_tool = false;
    let mut stop = None;
    while let Ok(e) = rx.try_recv() {
        match e {
            ProviderStreamEvent::ToolUseStart { name, .. } => saw_tool = name == "echo",
            ProviderStreamEvent::Stop(s) => stop = Some(s),
            _ => {}
        }
    }
    assert!(saw_tool);
    assert_eq!(stop, Some(StopReason::ToolUse));
}
