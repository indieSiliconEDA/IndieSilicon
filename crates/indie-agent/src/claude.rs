//! Anthropic Messages API provider: streams a turn over SSE and republishes it as
//! [`ProviderStreamEvent`]s.
//!
//! Request features used: streaming, tool use, and prompt caching (`cache_control` on the last
//! tool, the system prompt, and the last user message, which is 3 of the 4 allowed
//! breakpoints). `thinking` is deliberately not set, so each model uses its own default; any
//! thinking blocks that come back are preserved verbatim for the next request.

use std::time::Duration;

use async_trait::async_trait;
use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::keys::ApiKey;
use crate::message::Role;
use crate::provider::{
    Provider, ProviderError, ProviderRequest, ProviderStreamEvent, StopReason, Usage,
};

pub const ANTHROPIC_API_URL: &str = "https://api.anthropic.com/v1/messages";
pub const ANTHROPIC_VERSION: &str = "2023-06-01";
/// Default model: Claude Sonnet 5.5. (Opus 5.5 is `claude-opus-5-5`.)
pub const DEFAULT_MODEL: &str = "claude-sonnet-5-5";

const MAX_RETRIES: u32 = 2;

pub struct ClaudeProvider {
    api_key: ApiKey,
    model: String,
    url: String,
    client: reqwest::Client,
}

impl ClaudeProvider {
    pub fn new(api_key: ApiKey, model: impl Into<String>) -> Self {
        Self {
            api_key,
            model: model.into(),
            url: ANTHROPIC_API_URL.to_string(),
            client: reqwest::Client::new(),
        }
    }

    /// Points the provider at another endpoint (tests use a local fake server).
    pub fn with_url(mut self, url: impl Into<String>) -> Self {
        self.url = url.into();
        self
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// What `stream_message` would send, with the key replaced by a placeholder. Nothing is
    /// sent anywhere.
    pub fn request_preview(&self, req: &ProviderRequest) -> Value {
        request_preview(&self.url, &self.model, req)
    }

    async fn send(&self, body: &Value) -> Result<reqwest::Response, ProviderError> {
        let mut attempt = 0;
        loop {
            let response = self
                .client
                .post(&self.url)
                .header("x-api-key", self.api_key.expose())
                .header("anthropic-version", ANTHROPIC_VERSION)
                .header("content-type", "application/json")
                .json(body)
                .send()
                .await
                .map_err(|e| ProviderError::Request(e.without_url().to_string()))?;
            let status = response.status();
            if status.is_success() {
                return Ok(response);
            }
            let retryable = matches!(status.as_u16(), 429 | 500 | 502 | 503 | 529);
            if retryable && attempt < MAX_RETRIES {
                let wait = response
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(1 << attempt)
                    .min(30);
                attempt += 1;
                tokio::time::sleep(Duration::from_secs(wait)).await;
                continue;
            }
            let text = response.text().await.unwrap_or_default();
            let message = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| {
                    v.pointer("/error/message")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or(text);
            return Err(ProviderError::Api(format!("{status}: {message}")));
        }
    }
}

/// The request `ClaudeProvider` would send to `url`, with the key header redacted. Needs no key,
/// so `indie ask --dry-run` works before `indie auth login`.
pub fn request_preview(url: &str, model: &str, req: &ProviderRequest) -> Value {
    json!({
        "method": "POST",
        "url": url,
        "headers": {
            "x-api-key": "<redacted>",
            "anthropic-version": ANTHROPIC_VERSION,
            "content-type": "application/json",
        },
        "body": build_request_body(model, req),
    })
}

/// The JSON body sent to the Messages API.
pub fn build_request_body(model: &str, req: &ProviderRequest) -> Value {
    let mut messages = serde_json::to_value(&req.messages).unwrap_or(Value::Null);
    // Cache breakpoint on the newest user content so each loop iteration reads the prior
    // prefix from cache. (Thinking blocks can't carry cache_control, so only user turns.)
    if req.messages.last().is_some_and(|m| m.role == Role::User)
        && let Some(block) = messages
            .as_array_mut()
            .and_then(|m| m.last_mut())
            .and_then(|m| m.get_mut("content"))
            .and_then(Value::as_array_mut)
            .and_then(|c| c.last_mut())
            .and_then(Value::as_object_mut)
    {
        block.insert("cache_control".into(), json!({"type": "ephemeral"}));
    }

    let mut tools: Vec<Value> = req
        .tools
        .iter()
        .map(|t| {
            json!({
                "name": t.name,
                "description": t.description,
                "input_schema": t.input_schema,
            })
        })
        .collect();
    if let Some(last) = tools.last_mut().and_then(Value::as_object_mut) {
        last.insert("cache_control".into(), json!({"type": "ephemeral"}));
    }

    let mut body = json!({
        "model": model,
        "max_tokens": req.max_tokens,
        "stream": true,
        "system": [{
            "type": "text",
            "text": req.system_prompt,
            "cache_control": {"type": "ephemeral"},
        }],
        "messages": messages,
    });
    if !tools.is_empty() {
        body["tools"] = Value::Array(tools);
    }
    body
}

#[async_trait]
impl Provider for ClaudeProvider {
    fn name(&self) -> &'static str {
        "claude"
    }

    async fn stream_message(
        &self,
        request: ProviderRequest,
        tx: mpsc::UnboundedSender<ProviderStreamEvent>,
    ) -> Result<(), ProviderError> {
        if self.api_key.expose().trim().is_empty() {
            return Err(ProviderError::MissingApiKey("claude".to_string()));
        }
        let body = build_request_body(&self.model, &request);
        let response = self.send(&body).await?;

        let mut stream = response.bytes_stream().eventsource();
        let mut state = SseState::default();
        while let Some(event) = stream.next().await {
            let event = event.map_err(|e| ProviderError::StreamParse(e.to_string()))?;
            if event.data.is_empty() || event.data == "[DONE]" {
                continue;
            }
            let payload: Value = serde_json::from_str(&event.data)
                .map_err(|e| ProviderError::StreamParse(format!("{e}: {}", event.data)))?;
            handle_sse_event(&payload, &mut state, &tx)?;
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
enum OpenBlock {
    #[default]
    None,
    Text,
    ToolUse,
    Thinking {
        thinking: String,
        signature: String,
    },
}

/// Tracks the content block currently open in the SSE stream.
#[derive(Debug, Default)]
pub struct SseState {
    open: OpenBlock,
    /// Usage from `message_start`, merged with `message_delta`'s and emitted once.
    usage: Usage,
}

fn usage_from(v: Option<&Value>) -> Option<Usage> {
    let v = v?;
    let get = |k: &str| v.get(k).and_then(Value::as_u64);
    let u = Usage {
        input_tokens: get("input_tokens"),
        output_tokens: get("output_tokens"),
        cache_creation_input_tokens: get("cache_creation_input_tokens"),
        cache_read_input_tokens: get("cache_read_input_tokens"),
    };
    (u != Usage::default()).then_some(u)
}

/// Translates one SSE payload into zero or more [`ProviderStreamEvent`]s.
pub fn handle_sse_event(
    payload: &Value,
    state: &mut SseState,
    tx: &mpsc::UnboundedSender<ProviderStreamEvent>,
) -> Result<(), ProviderError> {
    let s = |p: &str| {
        payload
            .pointer(p)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let send = |e: ProviderStreamEvent| {
        let _ = tx.send(e);
    };
    match payload.get("type").and_then(Value::as_str).unwrap_or("") {
        "message_start" => {
            if let Some(u) = usage_from(payload.pointer("/message/usage")) {
                state.usage = u;
            }
        }
        "content_block_start" => match s("/content_block/type").as_str() {
            "tool_use" => {
                state.open = OpenBlock::ToolUse;
                send(ProviderStreamEvent::ToolUseStart {
                    id: s("/content_block/id"),
                    name: s("/content_block/name"),
                });
            }
            "thinking" => {
                state.open = OpenBlock::Thinking {
                    thinking: s("/content_block/thinking"),
                    signature: s("/content_block/signature"),
                };
            }
            "redacted_thinking" => {
                state.open = OpenBlock::None;
                send(ProviderStreamEvent::RedactedThinking {
                    data: s("/content_block/data"),
                });
            }
            "text" => {
                state.open = OpenBlock::Text;
                let initial = s("/content_block/text");
                if !initial.is_empty() {
                    send(ProviderStreamEvent::TextDelta(initial));
                }
            }
            _ => state.open = OpenBlock::None,
        },
        "content_block_delta" => match s("/delta/type").as_str() {
            "text_delta" => send(ProviderStreamEvent::TextDelta(s("/delta/text"))),
            "input_json_delta" => send(ProviderStreamEvent::ToolUseInputDelta {
                partial_json: s("/delta/partial_json"),
            }),
            "thinking_delta" => {
                if let OpenBlock::Thinking { thinking, .. } = &mut state.open {
                    thinking.push_str(&s("/delta/thinking"));
                }
            }
            "signature_delta" => {
                if let OpenBlock::Thinking { signature, .. } = &mut state.open {
                    signature.push_str(&s("/delta/signature"));
                }
            }
            _ => {}
        },
        "content_block_stop" => match std::mem::take(&mut state.open) {
            OpenBlock::ToolUse => send(ProviderStreamEvent::ToolUseEnd),
            OpenBlock::Thinking {
                thinking,
                signature,
            } => send(ProviderStreamEvent::Thinking {
                thinking,
                signature,
            }),
            OpenBlock::Text | OpenBlock::None => {}
        },
        "message_delta" => {
            if let Some(u) = usage_from(payload.get("usage")) {
                // `message_delta` usage is cumulative: its fields replace the start values.
                let m = &mut state.usage;
                m.input_tokens = u.input_tokens.or(m.input_tokens);
                m.output_tokens = u.output_tokens.or(m.output_tokens);
                m.cache_creation_input_tokens = u
                    .cache_creation_input_tokens
                    .or(m.cache_creation_input_tokens);
                m.cache_read_input_tokens = u.cache_read_input_tokens.or(m.cache_read_input_tokens);
            }
            if state.usage != Usage::default() {
                send(ProviderStreamEvent::Usage(std::mem::take(&mut state.usage)));
            }
            if let Some(reason) = payload
                .pointer("/delta/stop_reason")
                .and_then(Value::as_str)
            {
                send(ProviderStreamEvent::Stop(match reason {
                    "end_turn" | "stop_sequence" => StopReason::EndTurn,
                    "tool_use" => StopReason::ToolUse,
                    "max_tokens" => StopReason::MaxTokens,
                    "refusal" => StopReason::Refusal,
                    other => StopReason::Other(other.to_string()),
                }));
            }
        }
        "error" => {
            let msg = s("/error/message");
            return Err(ProviderError::Api(if msg.is_empty() {
                "unknown streaming error".to_string()
            } else {
                msg
            }));
        }
        _ => {} // ping, message_stop, unknown future events
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{ContentBlock, Message};
    use indie_toolhost::{Effect, ToolSpec};
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn request() -> ProviderRequest {
        let tool = |name: &str| ToolSpec {
            name: name.into(),
            description: name.to_uppercase(),
            input_schema: json!({"type": "object"}),
            effect: Effect::ReadOnly,
        };
        ProviderRequest {
            system_prompt: "sys".into(),
            messages: vec![Message::user_text("hi")],
            tools: vec![tool("a"), tool("b")],
            max_tokens: 1234,
        }
    }

    #[test]
    fn body_has_cache_breakpoints_and_no_sampling_params() {
        let body = build_request_body(DEFAULT_MODEL, &request());
        assert_eq!(body["model"], "claude-sonnet-5-5");
        assert_eq!(body["max_tokens"], 1234);
        assert_eq!(body["stream"], true);
        assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
        assert!(body["tools"][0].get("cache_control").is_none());
        assert_eq!(body["tools"][1]["cache_control"]["type"], "ephemeral");
        assert_eq!(
            body["messages"][0]["content"][0]["cache_control"]["type"],
            "ephemeral"
        );
        for k in ["temperature", "top_p", "top_k", "thinking", "tool_choice"] {
            assert!(body.get(k).is_none(), "{k} must not be sent");
        }
    }

    #[test]
    fn assistant_tail_gets_no_cache_control() {
        let mut r = request();
        r.messages.push(Message::assistant(vec![ContentBlock::Text {
            text: "x".into(),
        }]));
        let body = build_request_body(DEFAULT_MODEL, &r);
        assert!(
            body["messages"][1]["content"][0]
                .get("cache_control")
                .is_none()
        );
    }

    #[test]
    fn preview_redacts_the_key() {
        let p = ClaudeProvider::new(ApiKey::new("sk-ant-SECRET"), DEFAULT_MODEL);
        let text = p.request_preview(&request()).to_string();
        assert!(!text.contains("SECRET"));
        assert!(text.contains("<redacted>"));
    }

    const SSE: &str = include_str!("../tests/fixtures/stream_tool_use.sse");

    fn collect(sse: &str) -> Result<Vec<ProviderStreamEvent>, ProviderError> {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut state = SseState::default();
        let mut result = Ok(());
        for block in sse.split("\n\n") {
            let Some(data) = block.lines().find_map(|l| l.strip_prefix("data: ")) else {
                continue;
            };
            let payload: Value = serde_json::from_str(data).unwrap();
            if let Err(e) = handle_sse_event(&payload, &mut state, &tx) {
                result = Err(e);
                break;
            }
        }
        drop(tx);
        let mut out = Vec::new();
        while let Ok(e) = rx.try_recv() {
            out.push(e);
        }
        result.map(|()| out)
    }

    #[test]
    fn parses_thinking_text_and_tool_use_fixture() {
        let events = collect(SSE).unwrap();
        assert!(events.contains(&ProviderStreamEvent::Thinking {
            thinking: String::new(),
            signature: "EqQBsig".into()
        }));
        let text: String = events
            .iter()
            .filter_map(|e| match e {
                ProviderStreamEvent::TextDelta(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "Let me lint it.");
        let json: String = events
            .iter()
            .filter_map(|e| match e {
                ProviderStreamEvent::ToolUseInputDelta { partial_json } => {
                    Some(partial_json.as_str())
                }
                _ => None,
            })
            .collect();
        assert_eq!(json, "{\"path\": \"rtl/counter.v\"}");
        assert!(events.contains(&ProviderStreamEvent::ToolUseStart {
            id: "toolu_01".into(),
            name: "read_file".into()
        }));
        assert!(events.contains(&ProviderStreamEvent::ToolUseEnd));
        assert_eq!(
            events.last(),
            Some(&ProviderStreamEvent::Stop(StopReason::ToolUse))
        );
        assert!(events.iter().any(|e| matches!(
            e,
            ProviderStreamEvent::Usage(Usage {
                input_tokens: Some(120),
                output_tokens: Some(57),
                cache_read_input_tokens: Some(900),
                ..
            })
        )));
    }

    #[test]
    fn stream_error_event_is_an_error() {
        let sse = "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n";
        let err = collect(sse).unwrap_err();
        assert!(matches!(err, ProviderError::Api(m) if m == "Overloaded"));
    }

    /// Serves one canned HTTP response on localhost and returns the request it saw.
    fn serve_once(
        status: &str,
        content_type: &str,
        body: String,
    ) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1/messages", listener.local_addr().unwrap());
        let status = status.to_string();
        let content_type = content_type.to_string();
        let handle = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = sock.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf).to_string();
                if let Some(split) = text.find("\r\n\r\n") {
                    let len = text[..split]
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if buf.len() >= split + 4 + len {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            let resp = format!(
                "HTTP/1.1 {status}\r\ncontent-type: {content_type}\r\nconnection: close\r\n\r\n{body}"
            );
            sock.write_all(resp.as_bytes()).unwrap();
            String::from_utf8_lossy(&buf).to_string()
        });
        (url, handle)
    }

    #[tokio::test]
    async fn streams_a_turn_over_http_and_sends_the_key_header() {
        let (url, server) = serve_once("200 OK", "text/event-stream", SSE.to_string());
        let p = ClaudeProvider::new(ApiKey::new("sk-test-123"), "m").with_url(url);
        let (tx, mut rx) = mpsc::unbounded_channel();
        p.stream_message(request(), tx).await.unwrap();
        let mut got = Vec::new();
        while let Ok(e) = rx.try_recv() {
            got.push(e);
        }
        assert_eq!(
            got.last(),
            Some(&ProviderStreamEvent::Stop(StopReason::ToolUse))
        );
        let seen = server.join().unwrap().to_ascii_lowercase();
        assert!(seen.contains("x-api-key: sk-test-123"));
        assert!(seen.contains("anthropic-version: 2023-06-01"));
        assert!(seen.contains("\"cache_control\""));
    }

    #[tokio::test]
    async fn http_errors_surface_the_api_message() {
        let body = json!({"type": "error", "error": {"type": "authentication_error", "message": "invalid x-api-key"}}).to_string();
        let (url, _server) = serve_once("401 Unauthorized", "application/json", body);
        let p = ClaudeProvider::new(ApiKey::new("bad"), "m").with_url(url);
        let (tx, _rx) = mpsc::unbounded_channel();
        let err = p.stream_message(request(), tx).await.unwrap_err();
        assert!(err.to_string().contains("invalid x-api-key"), "{err}");
    }
}
