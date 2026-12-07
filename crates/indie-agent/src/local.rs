//! Local model provider: a chat server on this machine. Ollama is spoken to in its native
//! `POST {base}/api/chat` (NDJSON), because only that endpoint can set the context window per
//! request (`options.num_ctx`); Ollama's `/v1` endpoint cannot, and the agent's prompts are
//! bigger than its usual 4096-token default. Any other OpenAI-compatible server (llama.cpp
//! `llama-server`) gets `POST {base}/v1/chat/completions` over SSE. Which one is decided once,
//! by `GET /api/tags` answering with a model list. Both republish as [`ProviderStreamEvent`]s,
//! exactly like [`crate::claude::ClaudeProvider`].
//!
//! Privacy: the base URL must be loopback unless `allow_remote = true`, so source code never
//! leaves the machine by accident. No key is needed; `INDIE_LOCAL_API_KEY` is sent as a bearer
//! token only when set. Cancelling (dropping the `stream_message` future) drops the response
//! and closes the connection.
//!
//! Tool calls: the model only sees the tools the orchestrator passes in (the allowlisted
//! layer), and the orchestrator re-checks every call before running it. Some small models
//! write the call as JSON text instead of a `tool_calls` field; that text is converted only
//! when it is exactly `{"name": <offered tool>, "arguments": {..}}`, or when it has one of the two
//! defects small models make (unquoted keys, raw newlines inside strings) and the repaired object
//! is valid for the offered tool's schema. Anything else stays text and is never run.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use indie_project::AgentSection;
use indie_toolhost::ToolSpec;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::keys::ApiKey;
use crate::message::{ContentBlock, Role};
use crate::provider::{
    Provider, ProviderError, ProviderRequest, ProviderStreamEvent, StopReason, Usage,
};

pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:11434";
pub const BASE_URL_ENV: &str = "INDIE_LOCAL_BASE_URL";
pub const MODEL_ENV: &str = "INDIE_LOCAL_MODEL";
pub const NUM_CTX_ENV: &str = "INDIE_LOCAL_NUM_CTX";
/// Context window asked of Ollama. The agent's prompts reach 6k tokens; Ollama's default is 4096.
pub const DEFAULT_NUM_CTX: u32 = 16_384;
pub const API_KEY_ENV: &str = "INDIE_LOCAL_API_KEY";

const MIN_NUM_CTX: u32 = 1024;

/// Where the local model is. An empty `model` means "not chosen yet".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalConfig {
    pub base_url: String,
    pub model: String,
    pub allow_remote: bool,
    /// Ollama only: `options.num_ctx` of every request.
    pub num_ctx: u32,
}

impl Default for LocalConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_string(),
            model: String::new(),
            allow_remote: false,
            num_ctx: DEFAULT_NUM_CTX,
        }
    }
}

impl LocalConfig {
    /// Precedence: environment, then `[agent]`, then the default. Blank values are ignored.
    pub fn resolve(
        section: Option<&AgentSection>,
        env_base: Option<&str>,
        env_model: Option<&str>,
    ) -> Self {
        let d = Self::default();
        let nonblank = |s: &str| {
            let s = s.trim();
            (!s.is_empty()).then(|| s.to_string())
        };
        let pick = |env: Option<&str>, field: Option<&String>| {
            env.and_then(nonblank)
                .or_else(|| field.map(String::as_str).and_then(nonblank))
        };
        Self {
            base_url: pick(env_base, section.and_then(|s| s.local_base_url.as_ref()))
                .unwrap_or(d.base_url),
            model: pick(env_model, section.and_then(|s| s.local_model.as_ref())).unwrap_or(d.model),
            allow_remote: section.and_then(|s| s.allow_remote).unwrap_or(false),
            num_ctx: section
                .and_then(|s| s.local_num_ctx)
                .unwrap_or(d.num_ctx)
                .max(MIN_NUM_CTX),
        }
    }

    pub fn from_env(section: Option<&AgentSection>) -> Self {
        let mut c = Self::resolve(
            section,
            std::env::var(BASE_URL_ENV).ok().as_deref(),
            std::env::var(MODEL_ENV).ok().as_deref(),
        );
        if let Some(n) = std::env::var(NUM_CTX_ENV)
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
        {
            c.num_ctx = n.max(MIN_NUM_CTX);
        }
        c
    }

    /// The server root without a trailing slash or `/v1` (so `http://host:8080/v1` works),
    /// or the user-facing reason it is refused.
    pub fn checked_base(&self) -> Result<String, String> {
        let raw = self.base_url.trim();
        let url = reqwest::Url::parse(raw)
            .map_err(|e| format!("the local server address '{raw}' is not a valid URL: {e}"))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(format!(
                "the local server address '{raw}' must be http or https"
            ));
        }
        let loopback = is_loopback_host(url.host_str().unwrap_or_default());
        if !loopback && !self.allow_remote {
            return Err(format!(
                "'{raw}' is not on this machine, and your code would be sent to it. \
                 To allow that on purpose, set `allow_remote = true` under [agent] in indie.toml."
            ));
        }
        let base = raw.trim_end_matches('/');
        Ok(base.strip_suffix("/v1").unwrap_or(base).to_string())
    }

    /// Where the OpenAI-compatible API lives: the address as given when it already names a
    /// version (`.../v1`, Gemini's `.../v1beta/openai`), otherwise the server root plus `/v1`.
    pub fn openai_base(&self) -> Result<String, String> {
        let root = self.checked_base()?;
        let raw = self.base_url.trim().trim_end_matches('/');
        Ok(if raw.ends_with("/v1") || raw.contains("/openai") {
            raw.to_string()
        } else {
            format!("{root}/v1")
        })
    }

    /// The host of a server that is not on this machine (`None` for a loopback address).
    pub fn remote_host(&self) -> Option<String> {
        let url = reqwest::Url::parse(self.base_url.trim()).ok()?;
        let host = url.host_str()?;
        (!is_loopback_host(host)).then(|| host.to_ascii_lowercase())
    }
}

fn is_loopback_host(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// The bearer key: `INDIE_LOCAL_API_KEY`, else, for a server that is not on this machine, the key
/// saved in the OS keychain for exactly that host (so a key never goes to another server).
fn api_key_for(cfg: &LocalConfig) -> Option<ApiKey> {
    if let Some(k) = std::env::var(API_KEY_ENV)
        .ok()
        .filter(|k| !k.trim().is_empty())
    {
        return Some(ApiKey::new(k));
    }
    use crate::keys::KeyStore as _;
    let host = cfg.remote_host()?;
    crate::keys::EndpointKeyStore::for_host(&host)
        .get()
        .ok()
        .flatten()
}

pub struct LocalProvider {
    base: String,
    /// Where `/chat/completions` and `/models` live (see [`LocalConfig::openai_base`]).
    openai: String,
    model: String,
    num_ctx: u32,
    api_key: Option<ApiKey>,
    client: reqwest::Client,
    /// Is this Ollama (`/api/tags` lists models)? Asked once, at the first request.
    ollama: tokio::sync::OnceCell<bool>,
}

fn client(connect: Duration, read: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        // A loopback server must not bounce a request somewhere else.
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(connect)
        // Idle time between chunks; a cold model can take a while to load before the first one.
        .read_timeout(read)
        .build()
        .unwrap_or_default()
}

impl LocalProvider {
    /// Refuses a non-loopback base URL unless `cfg.allow_remote`. The key: `INDIE_LOCAL_API_KEY`,
    /// or the one saved in the OS keychain for a remote host.
    pub fn new(cfg: &LocalConfig) -> Result<Self, ProviderError> {
        let base = cfg.checked_base().map_err(ProviderError::Config)?;
        let openai = cfg.openai_base().map_err(ProviderError::Config)?;
        let api_key = api_key_for(cfg);
        Ok(Self {
            base,
            openai,
            model: cfg.model.trim().to_string(),
            num_ctx: cfg.num_ctx,
            api_key,
            client: client(Duration::from_secs(5), Duration::from_secs(300)),
            ollama: tokio::sync::OnceCell::new(),
        })
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// What `stream_message` would send. Nothing is sent anywhere. The server kind is only known
    /// after the first request, so until then the Ollama form is shown; an OpenAI-compatible
    /// server gets the `/v1` form.
    pub fn request_preview(&self, req: &ProviderRequest) -> Value {
        let mut headers = json!({"content-type": "application/json"});
        if self.api_key.is_some() {
            headers["authorization"] = json!("Bearer <redacted>");
        }
        if self.ollama.get() == Some(&false) {
            return json!({
                "method": "POST",
                "url": format!("{}/chat/completions", self.openai),
                "headers": headers,
                "body": build_request_body(&self.model, req),
            });
        }
        json!({
            "method": "POST",
            "url": format!("{}/api/chat", self.base),
            "headers": headers,
            "body": build_native_body(&self.model, self.num_ctx, req),
            "note": "Ollama form; another OpenAI-compatible server gets /v1/chat/completions",
        })
    }

    async fn is_ollama(&self) -> bool {
        *self
            .ollama
            .get_or_init(|| async {
                let r = self
                    .client
                    .get(format!("{}/api/tags", self.base))
                    .timeout(Duration::from_secs(3))
                    .send()
                    .await;
                match r {
                    Ok(r) if r.status().is_success() => r
                        .json::<Value>()
                        .await
                        .is_ok_and(|v| v.get("models").is_some_and(Value::is_array)),
                    _ => false,
                }
            })
            .await
    }

    async fn send(&self, url: String, body: &Value) -> Result<reqwest::Response, ProviderError> {
        let mut rb = self.client.post(url).json(body);
        if let Some(k) = &self.api_key {
            rb = rb.bearer_auth(k.expose());
        }
        let response = rb.send().await.map_err(|e| {
            let e = e.without_url();
            ProviderError::Request(if e.is_connect() {
                format!(
                    "cannot reach the local model server at {} (is Ollama running?): {e}",
                    self.base
                )
            } else {
                e.to_string()
            })
        })?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let text = response.text().await.unwrap_or_default();
        let message =
            error_message(&serde_json::from_str(&text).unwrap_or(Value::Null)).unwrap_or(text);
        let hint = if status.as_u16() == 404 {
            format!(" (is the model pulled? try `ollama pull {}`)", self.model)
        } else {
            String::new()
        };
        Err(ProviderError::Api(format!("{status}: {message}{hint}")))
    }

    /// Ollama: `POST /api/chat`, one JSON object per line.
    async fn stream_native(
        &self,
        request: ProviderRequest,
        tx: mpsc::UnboundedSender<ProviderStreamEvent>,
    ) -> Result<(), ProviderError> {
        let body = build_native_body(&self.model, self.num_ctx, &request);
        let response = self.send(format!("{}/api/chat", self.base), &body).await?;
        let mut turn = Turn::new(request.tools, tx);
        let mut stream = response.bytes_stream();
        let mut buf: Vec<u8> = Vec::new();
        while let Some(bytes) = stream.next().await {
            buf.extend_from_slice(&bytes.map_err(|e| ProviderError::StreamParse(e.to_string()))?);
            while let Some(nl) = buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buf.drain(..=nl).collect();
                turn.native_line(&line)?;
                if !turn.alive {
                    return Ok(()); // the receiver is gone: dropping `stream` closes the connection
                }
            }
        }
        turn.native_line(&buf)?; // a last line without a newline
        turn.finish()
    }

    /// Any other OpenAI-compatible server: `POST /v1/chat/completions` over SSE.
    async fn stream_openai(
        &self,
        request: ProviderRequest,
        tx: mpsc::UnboundedSender<ProviderStreamEvent>,
    ) -> Result<(), ProviderError> {
        let body = build_request_body(&self.model, &request);
        let response = self
            .send(format!("{}/chat/completions", self.openai), &body)
            .await?;
        let mut turn = Turn::new(request.tools, tx);

        let mut stream = response.bytes_stream().eventsource();
        while let Some(event) = stream.next().await {
            let event = event.map_err(|e| ProviderError::StreamParse(e.to_string()))?;
            if event.data.is_empty() {
                continue;
            }
            if event.data == "[DONE]" {
                turn.done = true;
                break;
            }
            let payload: Value = serde_json::from_str(&event.data)
                .map_err(|e| ProviderError::StreamParse(format!("{e}: {}", event.data)))?;
            turn.chunk(&payload)?;
            if !turn.alive {
                return Ok(()); // the receiver is gone: dropping `stream` closes the connection
            }
        }
        turn.finish()
    }
}

/// `{"error": "text"}` or `{"error": {"message": "text"}}`.
fn error_message(v: &Value) -> Option<String> {
    let e = v.get("error")?;
    e.as_str()
        .or_else(|| e.get("message").and_then(Value::as_str))
        .map(str::to_string)
}

/// The JSON body for `/v1/chat/completions`.
pub fn build_request_body(model: &str, req: &ProviderRequest) -> Value {
    let mut messages = vec![json!({"role": "system", "content": req.system_prompt})];
    for m in &req.messages {
        let mut text = Vec::new();
        let mut calls = Vec::new();
        for block in &m.content {
            match block {
                ContentBlock::Text { text: t } => text.push(t.as_str()),
                ContentBlock::ToolUse { id, name, input } => calls.push(json!({
                    "id": id,
                    "type": "function",
                    "function": {"name": name, "arguments": input.to_string()},
                })),
                // Tool results answer the assistant's tool_calls, so they come before any text.
                ContentBlock::ToolResult {
                    tool_use_id,
                    content,
                    ..
                } => messages
                    .push(json!({"role": "tool", "tool_call_id": tool_use_id, "content": content})),
                // Claude-only reasoning blocks mean nothing to another model.
                ContentBlock::Thinking { .. } | ContentBlock::RedactedThinking { .. } => {}
            }
        }
        let text = text.join("\n");
        match m.role {
            Role::User if !text.is_empty() => {
                messages.push(json!({"role": "user", "content": text}));
            }
            Role::Assistant => {
                let mut msg = json!({"role": "assistant", "content": text});
                if !calls.is_empty() {
                    msg["tool_calls"] = Value::Array(calls);
                }
                messages.push(msg);
            }
            Role::User => {}
        }
    }
    let mut body = json!({
        "model": model,
        "messages": messages,
        "max_tokens": req.max_tokens,
        "stream": true,
        "stream_options": {"include_usage": true},
    });
    if !req.tools.is_empty() {
        body["tools"] = req
            .tools
            .iter()
            .map(|t| {
                json!({"type": "function", "function": {
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.input_schema,
                }})
            })
            .collect();
    }
    body
}

/// The JSON body for Ollama's `POST /api/chat`: the same history as [`build_request_body`], with
/// tool-call arguments as objects, tool results named by tool, and `options.num_ctx`.
pub fn build_native_body(model: &str, num_ctx: u32, req: &ProviderRequest) -> Value {
    let mut messages = vec![json!({"role": "system", "content": req.system_prompt})];
    let mut names: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for m in &req.messages {
        let mut text = Vec::new();
        let mut calls = Vec::new();
        for block in &m.content {
            match block {
                ContentBlock::Text { text: t } => text.push(t.as_str()),
                ContentBlock::ToolUse { id, name, input } => {
                    names.insert(id, name);
                    calls.push(json!({"function": {"name": name, "arguments": input}}));
                }
                ContentBlock::ToolResult {
                    tool_use_id,
                    content,
                    ..
                } => messages.push(json!({
                    "role": "tool",
                    "tool_name": names.get(tool_use_id.as_str()).copied().unwrap_or_default(),
                    "content": content,
                })),
                ContentBlock::Thinking { .. } | ContentBlock::RedactedThinking { .. } => {}
            }
        }
        let text = text.join("\n");
        match m.role {
            Role::User if !text.is_empty() => {
                messages.push(json!({"role": "user", "content": text}));
            }
            Role::Assistant => {
                let mut msg = json!({"role": "assistant", "content": text});
                if !calls.is_empty() {
                    msg["tool_calls"] = Value::Array(calls);
                }
                messages.push(msg);
            }
            Role::User => {}
        }
    }
    let mut body = json!({
        "model": model,
        "messages": messages,
        "stream": true,
        "options": {"num_ctx": num_ctx, "num_predict": req.max_tokens},
    });
    if !req.tools.is_empty() {
        body["tools"] = req
            .tools
            .iter()
            .map(|t| {
                json!({"type": "function", "function": {
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.input_schema,
                }})
            })
            .collect();
    }
    body
}

#[async_trait]
impl Provider for LocalProvider {
    fn name(&self) -> &'static str {
        "local"
    }

    async fn stream_message(
        &self,
        request: ProviderRequest,
        tx: mpsc::UnboundedSender<ProviderStreamEvent>,
    ) -> Result<(), ProviderError> {
        if self.model.is_empty() {
            return Err(ProviderError::Config(
                "no local model chosen: set `local_model` under [agent] in indie.toml, or \
                 INDIE_LOCAL_MODEL"
                    .to_string(),
            ));
        }
        if self.is_ollama().await {
            self.stream_native(request, tx).await
        } else {
            self.stream_openai(request, tx).await
        }
    }
}

#[derive(Debug, PartialEq)]
enum TextMode {
    /// Only whitespace so far.
    Undecided,
    Stream,
    /// Looks like a JSON tool call: keep it back until the end.
    Hold,
}

struct PendingCall {
    index: u64,
    id: String,
    name: String,
    args: String,
}

static CALL_IDS: AtomicU64 = AtomicU64::new(0);

/// One streamed model turn.
struct Turn {
    offered: Vec<ToolSpec>,
    tx: mpsc::UnboundedSender<ProviderStreamEvent>,
    alive: bool,
    done: bool,
    mode: TextMode,
    text: String,
    calls: Vec<PendingCall>,
    finish: Option<String>,
    usage: Usage,
}

impl Turn {
    fn new(offered: Vec<ToolSpec>, tx: mpsc::UnboundedSender<ProviderStreamEvent>) -> Self {
        Self {
            offered,
            tx,
            alive: true,
            done: false,
            mode: TextMode::Undecided,
            text: String::new(),
            calls: Vec::new(),
            finish: None,
            usage: Usage::default(),
        }
    }

    fn emit(&mut self, e: ProviderStreamEvent) {
        self.alive &= self.tx.send(e).is_ok();
    }

    fn chunk(&mut self, payload: &Value) -> Result<(), ProviderError> {
        if let Some(msg) = error_message(payload) {
            return Err(ProviderError::Api(msg));
        }
        if let Some(u) = payload.get("usage").filter(|u| u.is_object()) {
            self.usage.input_tokens = u.get("prompt_tokens").and_then(Value::as_u64);
            self.usage.output_tokens = u.get("completion_tokens").and_then(Value::as_u64);
        }
        let Some(choice) = payload.pointer("/choices/0") else {
            return Ok(());
        };
        if let Some(c) = choice.pointer("/delta/content").and_then(Value::as_str) {
            self.content(c);
        }
        if let Some(calls) = choice
            .pointer("/delta/tool_calls")
            .and_then(Value::as_array)
        {
            for tc in calls {
                self.tool_call_delta(tc);
            }
        }
        if let Some(f) = choice.get("finish_reason").and_then(Value::as_str) {
            self.finish = Some(f.to_string());
        }
        Ok(())
    }

    /// One NDJSON line of Ollama's `/api/chat` stream.
    fn native_line(&mut self, line: &[u8]) -> Result<(), ProviderError> {
        let line = String::from_utf8_lossy(line);
        let line = line.trim();
        if line.is_empty() {
            return Ok(());
        }
        let v: Value = serde_json::from_str(line)
            .map_err(|e| ProviderError::StreamParse(format!("{e}: {line}")))?;
        if let Some(msg) = error_message(&v) {
            return Err(ProviderError::Api(msg));
        }
        if let Some(c) = v.pointer("/message/content").and_then(Value::as_str) {
            self.content(c);
        }
        // Each entry of `tool_calls` is a whole call, with the arguments as an object.
        if let Some(calls) = v.pointer("/message/tool_calls").and_then(Value::as_array) {
            for tc in calls {
                let args = match tc.pointer("/function/arguments") {
                    Some(Value::String(s)) => s.clone(),
                    Some(a @ Value::Object(_)) => a.to_string(),
                    _ => String::new(),
                };
                self.calls.push(PendingCall {
                    index: self.calls.len() as u64,
                    id: tc
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .into(),
                    name: tc
                        .pointer("/function/name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .into(),
                    args,
                });
            }
        }
        if v.get("done").and_then(Value::as_bool) == Some(true) {
            self.done = true;
            self.finish = Some(
                v.get("done_reason")
                    .and_then(Value::as_str)
                    .unwrap_or("stop")
                    .to_string(),
            );
            self.usage.input_tokens = v.get("prompt_eval_count").and_then(Value::as_u64);
            self.usage.output_tokens = v.get("eval_count").and_then(Value::as_u64);
        }
        Ok(())
    }

    fn content(&mut self, c: &str) {
        if c.is_empty() {
            return;
        }
        if self.mode == TextMode::Stream {
            return self.emit(ProviderStreamEvent::TextDelta(c.to_string()));
        }
        self.text.push_str(c);
        if self.mode == TextMode::Undecided {
            let t = self.text.trim_start();
            if t.is_empty() {
                return;
            }
            let json_like = !self.offered.is_empty() && t.starts_with(['{', '`']);
            if json_like {
                self.mode = TextMode::Hold;
            } else {
                self.mode = TextMode::Stream;
                let held = std::mem::take(&mut self.text);
                self.emit(ProviderStreamEvent::TextDelta(held));
            }
        }
    }

    /// Ollama sends a whole call in one chunk; OpenAI sends the arguments in pieces keyed by
    /// `index`. Both land in the same accumulator.
    fn tool_call_delta(&mut self, tc: &Value) {
        let id = tc.get("id").and_then(Value::as_str).unwrap_or_default();
        let index = tc.get("index").and_then(Value::as_u64).unwrap_or_else(|| {
            // No index: a call with an id is a new one, a bare fragment continues the last.
            if id.is_empty() && !self.calls.is_empty() {
                self.calls.len() as u64 - 1
            } else {
                self.calls.len() as u64
            }
        });
        let pos = match self.calls.iter().position(|c| c.index == index) {
            Some(p) => p,
            None => {
                self.calls.push(PendingCall {
                    index,
                    id: String::new(),
                    name: String::new(),
                    args: String::new(),
                });
                self.calls.len() - 1
            }
        };
        let call = &mut self.calls[pos];
        if !id.is_empty() {
            call.id = id.to_string();
        }
        if let Some(n) = tc.pointer("/function/name").and_then(Value::as_str)
            && !n.is_empty()
        {
            call.name = n.to_string();
        }
        match tc.pointer("/function/arguments") {
            Some(Value::String(s)) => call.args.push_str(s),
            Some(v @ Value::Object(_)) => call.args = v.to_string(),
            _ => {}
        }
    }

    fn finish(mut self) -> Result<(), ProviderError> {
        if self.finish.is_none() && !self.done {
            return Err(ProviderError::StreamParse(
                "the local model server closed the stream before the answer was complete".into(),
            ));
        }
        let text = std::mem::take(&mut self.text);
        let from_text = if self.mode == TextMode::Hold {
            tool_calls_from_text(&text, &self.offered)
        } else {
            Vec::new()
        };
        if !from_text.is_empty() {
            for (name, args) in from_text {
                self.calls.push(PendingCall {
                    index: u64::MAX,
                    id: String::new(),
                    name,
                    args,
                });
            }
        } else if !text.is_empty() {
            self.emit(ProviderStreamEvent::TextDelta(text));
        }
        let calls = std::mem::take(&mut self.calls);
        let any_calls = !calls.is_empty();
        for c in calls {
            let id = if c.id.is_empty() {
                format!("local_call_{}", CALL_IDS.fetch_add(1, Ordering::Relaxed))
            } else {
                c.id
            };
            self.emit(ProviderStreamEvent::ToolUseStart { id, name: c.name });
            if !c.args.is_empty() {
                self.emit(ProviderStreamEvent::ToolUseInputDelta {
                    partial_json: c.args,
                });
            }
            self.emit(ProviderStreamEvent::ToolUseEnd);
        }
        if self.usage != Usage::default() {
            let u = std::mem::take(&mut self.usage);
            self.emit(ProviderStreamEvent::Usage(u));
        }
        let stop = if any_calls {
            StopReason::ToolUse
        } else {
            match self.finish.as_deref() {
                None | Some("stop") => StopReason::EndTurn,
                Some("length") => StopReason::MaxTokens,
                Some("content_filter") => StopReason::Refusal,
                Some(other) => StopReason::Other(other.to_string()),
            }
        };
        self.emit(ProviderStreamEvent::Stop(stop));
        Ok(())
    }
}

/// `(name, arguments JSON)` for each `{"name", "arguments"}` object naming an offered tool, when
/// `text` is nothing but such objects (one or several, separated by white space), optionally
/// inside a code fence. Small models answer "write two files" with two objects in a row. One bad
/// object, or any other text, makes the whole answer plain text: nothing runs.
///
/// If the text is not valid JSON, one repair is tried for the two defects seen from a 3B model:
/// unquoted keys (and an unquoted offered tool name) and raw line breaks inside strings. The
/// repaired calls count only if every arguments object validates against its tool's schema.
fn tool_calls_from_text(text: &str, tools: &[ToolSpec]) -> Vec<(String, String)> {
    let t = text.trim();
    let t = match t.strip_prefix("```json").or_else(|| t.strip_prefix("```")) {
        Some(inner) => inner.trim().trim_end_matches("```").trim(),
        None => t,
    };
    let strict = parse_calls(t, tools);
    if !strict.is_empty() {
        return strict;
    }
    let repaired = repair_json(t, tools);
    if repaired == t {
        return Vec::new();
    }
    let calls = parse_calls(&repaired, tools);
    let valid = calls.iter().all(|(name, args)| {
        let schema = tools
            .iter()
            .find(|s| s.name == *name)
            .map(|s| &s.input_schema);
        let args = serde_json::from_str::<Value>(args).unwrap_or(Value::Null);
        schema.is_some_and(|sc| matches_schema(&args, sc))
    });
    if valid { calls } else { Vec::new() }
}

fn parse_calls(t: &str, tools: &[ToolSpec]) -> Vec<(String, String)> {
    let mut calls = Vec::new();
    for v in serde_json::Deserializer::from_str(t).into_iter::<Value>() {
        let Ok(v) = v else { return Vec::new() };
        let Some(call) = one_call(&v, tools) else {
            return Vec::new();
        };
        calls.push(call);
    }
    calls
}

fn one_call(v: &Value, tools: &[ToolSpec]) -> Option<(String, String)> {
    let obj = v.as_object().filter(|o| o.len() == 2)?;
    let name = obj.get("name")?.as_str()?;
    if !tools.iter().any(|t| t.name == name) {
        return None;
    }
    let args = match obj.get("arguments")? {
        a @ Value::Object(_) => a.clone(),
        // Some models double-encode the arguments.
        Value::String(s) => serde_json::from_str::<Value>(s)
            .ok()
            .filter(Value::is_object)?,
        _ => return None,
    };
    Some((name.to_string(), args.to_string()))
}

/// Quotes bare keys and an offered tool name used as a value, and escapes raw line breaks inside
/// string literals. Anything else is copied unchanged, so text that is not JSON stays unparseable.
fn repair_json(text: &str, tools: &[ToolSpec]) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 16);
    let (mut i, mut in_str, mut esc) = (0, false, false);
    // The last significant character outside strings: `{` or `,` means a key may follow, `:` a value.
    let mut prev = ' ';
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            match c {
                _ if esc => esc = false,
                '\\' => esc = true,
                '"' => in_str = false,
                '\n' => {
                    out.push_str("\\n");
                    i += 1;
                    continue;
                }
                '\r' => {
                    out.push_str("\\r");
                    i += 1;
                    continue;
                }
                '\t' => {
                    out.push_str("\\t");
                    i += 1;
                    continue;
                }
                _ => {}
            }
            out.push(c);
            i += 1;
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let next = chars[i..].iter().find(|c| !c.is_whitespace()).copied();
            let is_key = matches!(prev, '{' | ',') && next == Some(':');
            let is_tool = prev == ':' && tools.iter().any(|t| t.name == word);
            if is_key || is_tool {
                out.push('"');
                out.push_str(&word);
                out.push('"');
            } else {
                out.push_str(&word);
            }
            prev = 'w';
            continue;
        }
        if c == '"' {
            in_str = true;
        }
        if !c.is_whitespace() {
            prev = c;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// A small JSON-schema check, enough for tool inputs: an object whose keys are all declared in
/// `properties`, with every `required` key present and each value of the declared `type`.
/// `enum` is honoured. Unknown schema keywords are ignored, so an exotic schema is checked less
/// strictly, never more.
fn matches_schema(v: &Value, schema: &Value) -> bool {
    let Some(obj) = v.as_object() else {
        return false;
    };
    let props = schema.get("properties").and_then(Value::as_object);
    let required_ok = schema
        .get("required")
        .and_then(Value::as_array)
        .is_none_or(|r| {
            r.iter()
                .filter_map(Value::as_str)
                .all(|k| obj.contains_key(k))
        });
    let props_ok = obj.iter().all(|(k, val)| match props {
        Some(p) => p.get(k).is_some_and(|s| value_fits(val, s)),
        None => true,
    });
    required_ok && props_ok
}

fn value_fits(v: &Value, schema: &Value) -> bool {
    if let Some(options) = schema.get("enum").and_then(Value::as_array)
        && !options.contains(v)
    {
        return false;
    }
    match schema.get("type").and_then(Value::as_str) {
        Some("string") => v.is_string(),
        Some("integer") => v.is_i64() || v.is_u64(),
        Some("number") => v.is_number(),
        Some("boolean") => v.is_boolean(),
        Some("array") => v.is_array(),
        Some("object") => v.is_object(),
        _ => true,
    }
}

// ---------------------------------------------------------------------------------------
// Probe
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeStatus {
    /// Server up, model there, and (when the server says) it can call tools.
    Ready,
    NotRunning,
    /// The base URL is refused by the loopback rule or is not a URL.
    NotAllowed,
    /// No model chosen, or the server does not have it.
    ModelMissing,
    NoToolsCapability,
    /// The server answered, but not in a way we understand.
    Error,
}

/// What [`LocalProvider::probe`] found. `message` is written for the user.
#[derive(Debug, Clone, Serialize)]
pub struct Probe {
    pub base_url: String,
    pub status: ProbeStatus,
    pub ready: bool,
    /// `"ollama"` or `"openai-compatible"`, once a server answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<&'static str>,
    pub models: Vec<String>,
    pub model: String,
    pub model_present: bool,
    /// Whether the model can call tools. `None`: the server does not say.
    pub tools: Option<bool>,
    pub message: String,
}

impl LocalProvider {
    /// Asks the server what it has. Never fails: every outcome is a [`Probe`] with a reason.
    /// Ollama is recognised by `GET /api/tags` (and asked for the model's capabilities with
    /// `POST /api/show`); any other server is listed through `GET /v1/models`.
    pub async fn probe(cfg: &LocalConfig) -> Probe {
        let model = cfg.model.trim().to_string();
        let mut p = Probe {
            base_url: cfg.base_url.trim().to_string(),
            status: ProbeStatus::Error,
            ready: false,
            server: None,
            models: Vec::new(),
            model: model.clone(),
            model_present: false,
            tools: None,
            message: String::new(),
        };
        let base = match cfg.checked_base() {
            Ok(b) => b,
            Err(reason) => {
                p.status = ProbeStatus::NotAllowed;
                p.message = reason;
                return p;
            }
        };
        let http = client(Duration::from_secs(3), Duration::from_secs(10));
        let openai = cfg.openai_base().unwrap_or_else(|_| format!("{base}/v1"));
        let key = api_key_for(cfg);

        let listed = match http.get(format!("{base}/api/tags")).send().await {
            Ok(r) if r.status().is_success() => {
                p.server = Some("ollama");
                names(r.json().await.ok(), "/models", "name")
            }
            Ok(_) => match {
                let rb = http.get(format!("{openai}/models"));
                match &key {
                    Some(k) => rb.bearer_auth(k.expose()),
                    None => rb,
                }
            }
            .send()
            .await
            {
                Ok(r) if r.status().is_success() => {
                    p.server = Some("openai-compatible");
                    names(r.json().await.ok(), "/data", "id")
                }
                Ok(r) => {
                    p.message =
                        format!("{base} answered {} to the model list request.", r.status());
                    return p;
                }
                Err(e) => return unreachable_probe(p, &base, e),
            },
            Err(e) => return unreachable_probe(p, &base, e),
        };
        let Some(models) = listed else {
            p.message = format!("{base} answered, but not with a model list this app understands.");
            return p;
        };
        p.models = models;

        let ollama = p.server == Some("ollama");
        let have = p
            .models
            .iter()
            .any(|m| *m == model || (!model.contains(':') && *m == format!("{model}:latest")));
        p.model_present = !model.is_empty() && have;
        if !p.model_present {
            p.status = ProbeStatus::ModelMissing;
            let available = if p.models.is_empty() {
                "none".to_string()
            } else {
                p.models.join(", ")
            };
            p.message = if model.is_empty() {
                format!(
                    "No model is chosen. Set `local_model` under [agent] in indie.toml (or \
                     INDIE_LOCAL_MODEL). Available: {available}."
                )
            } else if ollama {
                format!(
                    "Ollama is running but does not have '{model}'. Download it with \
                     `ollama pull {model}`. Available: {available}."
                )
            } else {
                format!(
                    "The server does not list a model called '{model}'. Available: {available}."
                )
            };
            return p;
        }

        if ollama {
            let shown = http
                .post(format!("{base}/api/show"))
                .json(&json!({"model": model, "name": model}))
                .send()
                .await;
            if let Ok(r) = shown
                && r.status().is_success()
                && let Ok(v) = r.json::<Value>().await
                && let Some(caps) = v.get("capabilities").and_then(Value::as_array)
            {
                p.tools = Some(caps.iter().any(|c| c.as_str() == Some("tools")));
            }
        }
        if p.tools == Some(false) {
            p.status = ProbeStatus::NoToolsCapability;
            p.message = format!(
                "'{model}' does not support tool calls, so the assistant could not run \
                 lint, simulation or other tools with it. Choose a model that lists the \
                 `tools` capability (`ollama show {model}`), for example a Qwen2.5-Coder build."
            );
            return p;
        }
        p.status = ProbeStatus::Ready;
        p.ready = true;
        p.message = match p.tools {
            Some(true) => format!("Ready: '{model}' is available and can call tools."),
            _ => format!(
                "Ready: '{model}' is available (tool support is not reported by this server)."
            ),
        };
        p
    }
}

fn names(v: Option<Value>, list: &str, key: &str) -> Option<Vec<String>> {
    let items = v?.pointer(list)?.as_array()?.clone();
    Some(
        items
            .iter()
            .filter_map(|m| m.get(key).and_then(Value::as_str).map(str::to_string))
            .collect(),
    )
}

fn unreachable_probe(mut p: Probe, base: &str, e: reqwest::Error) -> Probe {
    if e.is_connect() {
        p.status = ProbeStatus::NotRunning;
        p.message = format!(
            "Nothing is listening at {base}. Start Ollama (open the app, or run `ollama serve`), \
             or set `local_base_url` to another OpenAI-compatible server such as llama-server."
        );
    } else {
        p.message = format!("{base} did not answer: {}", e.without_url());
    }
    p
}

#[cfg(test)]
mod tests;
