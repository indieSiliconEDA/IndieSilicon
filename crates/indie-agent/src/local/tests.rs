//! Tests against a fake local HTTP server. No real network, no real model.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, mpsc as std_mpsc};
use std::time::Duration;

use indie_toolhost::{Effect, ToolSpec};

use super::*;
use crate::message::Message;

struct Req {
    method: String,
    path: String,
    headers: String,
    body: String,
}

/// Serves every connection with `handler` on a loopback port. The thread lives until the
/// test process ends.
fn serve(handler: impl Fn(&Req, &mut TcpStream) + Send + Sync + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let handler = Arc::new(handler);
    std::thread::spawn(move || {
        for sock in listener.incoming() {
            let Ok(mut sock) = sock else { continue };
            let handler = handler.clone();
            std::thread::spawn(move || {
                if let Some(req) = read_request(&mut sock) {
                    handler(&req, &mut sock);
                }
            });
        }
    });
    base
}

/// Like [`serve`], for a server that is not Ollama: `/api/tags` is a 404, so the provider uses `/v1`.
fn serve_v1(handler: impl Fn(&Req, &mut TcpStream) + Send + Sync + 'static) -> String {
    serve(move |req, sock| {
        if req.path == "/api/tags" {
            respond(sock, "404 Not Found", "text/plain", "no");
        } else {
            handler(req, sock);
        }
    })
}

fn read_request(sock: &mut TcpStream) -> Option<Req> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = sock.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&buf).to_string();
        if let Some(split) = text.find("\r\n\r\n") {
            let head = &text[..split];
            let len = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|v| v.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            if buf.len() >= split + 4 + len {
                let mut first = head.lines().next()?.split(' ');
                return Some(Req {
                    method: first.next()?.to_string(),
                    path: first.next()?.to_string(),
                    headers: head.to_ascii_lowercase(),
                    body: text[split + 4..].to_string(),
                });
            }
        }
    }
}

fn respond(sock: &mut TcpStream, status: &str, ctype: &str, body: &str) {
    let _ = write!(
        sock,
        "HTTP/1.1 {status}\r\ncontent-type: {ctype}\r\nconnection: close\r\n\r\n{body}"
    );
}

fn sse_head(sock: &mut TcpStream) {
    let _ = write!(
        sock,
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n"
    );
}

fn sse_chunk(sock: &mut TcpStream, v: &Value) {
    let _ = write!(sock, "data: {v}\n\n");
    let _ = sock.flush();
}

fn sse_body(chunks: &[Value]) -> String {
    let mut s = String::new();
    for c in chunks {
        s.push_str(&format!("data: {c}\n\n"));
    }
    s.push_str("data: [DONE]\n\n");
    s
}

/// A chat server that answers every completion with `chunks`, and records the request.
fn chat_server(chunks: Vec<Value>) -> (String, Arc<Mutex<Vec<Req>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let body = sse_body(&chunks);
    let base = serve_v1(move |req, sock| {
        // Record before answering: the client may read the log as soon as the answer arrives.
        log.lock().unwrap().push(Req {
            method: req.method.clone(),
            path: req.path.clone(),
            headers: req.headers.clone(),
            body: req.body.clone(),
        });
        respond(sock, "200 OK", "text/event-stream", &body);
    });
    (base, seen)
}

fn delta(d: Value) -> Value {
    json!({"choices": [{"index": 0, "delta": d, "finish_reason": null}]})
}

fn finish(reason: &str) -> Value {
    json!({"choices": [{"index": 0, "delta": {}, "finish_reason": reason}]})
}

fn tool(name: &str) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: format!("{name} tool"),
        input_schema: json!({"type": "object", "properties": {"path": {"type": "string"}}}),
        effect: Effect::ReadOnly,
    }
}

fn request(tools: Vec<ToolSpec>) -> ProviderRequest {
    ProviderRequest {
        system_prompt: "sys".into(),
        messages: vec![Message::user_text("hi")],
        tools,
        max_tokens: 500,
    }
}

fn cfg(base: &str) -> LocalConfig {
    LocalConfig {
        base_url: base.into(),
        model: "qwen2.5-coder:3b".into(),
        ..LocalConfig::default()
    }
}

async fn run(base: &str, tools: Vec<ToolSpec>) -> Vec<ProviderStreamEvent> {
    let p = LocalProvider::new(&cfg(base)).unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    p.stream_message(request(tools), tx).await.unwrap();
    let mut out = Vec::new();
    while let Ok(e) = rx.try_recv() {
        out.push(e);
    }
    out
}

fn text_of(events: &[ProviderStreamEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            ProviderStreamEvent::TextDelta(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

/// `(id, name, joined argument JSON)` for each tool call, in order.
fn calls_of(events: &[ProviderStreamEvent]) -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    for e in events {
        match e {
            ProviderStreamEvent::ToolUseStart { id, name } => {
                out.push((id.clone(), name.clone(), String::new()))
            }
            ProviderStreamEvent::ToolUseInputDelta { partial_json } => {
                out.last_mut().unwrap().2.push_str(partial_json)
            }
            _ => {}
        }
    }
    out
}

#[tokio::test]
async fn streams_text_usage_and_sends_an_openai_request() {
    let (base, seen) = chat_server(vec![
        delta(json!({"role": "assistant", "content": "Hel"})),
        delta(json!({"content": "lo"})),
        finish("stop"),
        json!({"choices": [], "usage": {"prompt_tokens": 12, "completion_tokens": 3}}),
    ]);
    let events = run(&base, vec![tool("read_file")]).await;
    assert_eq!(text_of(&events), "Hello");
    assert!(events.contains(&ProviderStreamEvent::Usage(Usage {
        input_tokens: Some(12),
        output_tokens: Some(3),
        ..Default::default()
    })));
    assert_eq!(
        events.last(),
        Some(&ProviderStreamEvent::Stop(StopReason::EndTurn))
    );

    let seen = seen.lock().unwrap();
    assert_eq!(
        (seen[0].method.as_str(), seen[0].path.as_str()),
        ("POST", "/v1/chat/completions")
    );
    assert!(!seen[0].headers.contains("authorization"));
    let body: Value = serde_json::from_str(&seen[0].body).unwrap();
    assert_eq!(body["model"], "qwen2.5-coder:3b");
    assert_eq!(body["stream"], true);
    assert_eq!(body["messages"][0]["role"], "system");
    assert_eq!(body["messages"][1]["content"], "hi");
    assert_eq!(body["tools"][0]["type"], "function");
    assert_eq!(body["tools"][0]["function"]["name"], "read_file");
    assert_eq!(body["tools"][0]["function"]["parameters"]["type"], "object");
}

#[tokio::test]
async fn a_tool_call_in_one_chunk_ollama_style() {
    let (base, _) = chat_server(vec![
        delta(
            json!({"tool_calls": [{"id": "call_1", "type": "function", "function":
            {"name": "read_file", "arguments": "{\"path\":\"rtl/a.v\"}"}}]}),
        ),
        finish("stop"),
    ]);
    let events = run(&base, vec![tool("read_file")]).await;
    assert_eq!(
        calls_of(&events),
        vec![(
            "call_1".into(),
            "read_file".into(),
            "{\"path\":\"rtl/a.v\"}".into()
        )]
    );
    assert!(events.contains(&ProviderStreamEvent::ToolUseEnd));
    // Ollama says "stop" even for tool calls; the turn must still end as ToolUse.
    assert_eq!(
        events.last(),
        Some(&ProviderStreamEvent::Stop(StopReason::ToolUse))
    );
}

#[tokio::test]
async fn tool_calls_in_argument_deltas_openai_style() {
    let (base, _) = chat_server(vec![
        delta(
            json!({"tool_calls": [{"index": 0, "id": "c0", "type": "function",
            "function": {"name": "read_file", "arguments": ""}}]}),
        ),
        delta(json!({"tool_calls": [{"index": 0, "function": {"arguments": "{\"pa"}}]})),
        delta(json!({"tool_calls": [{"index": 0, "function": {"arguments": "th\":\"a.v\"}"}}]})),
        delta(
            json!({"tool_calls": [{"index": 1, "id": "c1", "type": "function",
            "function": {"name": "lint", "arguments": "{}"}}]}),
        ),
        finish("tool_calls"),
    ]);
    let events = run(&base, vec![tool("read_file"), tool("lint")]).await;
    assert_eq!(
        calls_of(&events),
        vec![
            ("c0".into(), "read_file".into(), "{\"path\":\"a.v\"}".into()),
            ("c1".into(), "lint".into(), "{}".into()),
        ]
    );
    assert_eq!(
        events.last(),
        Some(&ProviderStreamEvent::Stop(StopReason::ToolUse))
    );
}

#[tokio::test]
async fn json_text_that_names_an_offered_tool_becomes_a_tool_call() {
    let (base, _) = chat_server(vec![
        delta(json!({"content": "{\"name\": \"read_file\", "})),
        delta(json!({"content": "\"arguments\": {\"path\": \"a.v\"}}"})),
        finish("stop"),
    ]);
    let events = run(&base, vec![tool("read_file")]).await;
    assert_eq!(text_of(&events), "", "the JSON must not be shown as text");
    let calls = calls_of(&events);
    assert_eq!(calls.len(), 1);
    assert!(calls[0].0.starts_with("local_call_"));
    assert_eq!(calls[0].1, "read_file");
    assert_eq!(
        serde_json::from_str::<Value>(&calls[0].2).unwrap(),
        json!({"path": "a.v"})
    );
    assert_eq!(
        events.last(),
        Some(&ProviderStreamEvent::Stop(StopReason::ToolUse))
    );
}

#[tokio::test]
async fn malformed_or_unoffered_json_stays_text_and_is_never_a_call() {
    let cases = [
        "{\"name\": \"read_file\", \"arguments\": {\"path\": ", // cut off
        "{\"name\": \"rm_rf\", \"arguments\": {}}",             // not offered
        "{\"name\": \"read_file\", \"arguments\": {}, \"x\": 1}", // extra keys
        "{\"name\": \"read_file\", \"arguments\": [1]}",        // arguments not an object
        "{\"name\": \"read_file\", \"arguments\": {}} and more text", // trailing prose
    ];
    for case in cases {
        let (base, _) = chat_server(vec![delta(json!({"content": case})), finish("stop")]);
        let events = run(&base, vec![tool("read_file")]).await;
        assert_eq!(text_of(&events), case, "{case}");
        assert!(calls_of(&events).is_empty(), "{case}");
        assert_eq!(
            events.last(),
            Some(&ProviderStreamEvent::Stop(StopReason::EndTurn))
        );
    }
}

#[tokio::test]
async fn json_text_is_plain_text_when_no_tools_are_offered() {
    let json_text = "{\"name\": \"read_file\", \"arguments\": {}}";
    let (base, _) = chat_server(vec![delta(json!({"content": json_text})), finish("stop")]);
    let events = run(&base, vec![]).await;
    assert_eq!(text_of(&events), json_text);
    assert!(calls_of(&events).is_empty());
}

#[test]
fn fenced_and_double_encoded_calls_are_accepted() {
    let offered = vec![tool("read_file")];
    let fenced = "```json\n{\"name\":\"read_file\",\"arguments\":{\"path\":\"a\"}}\n```";
    assert_eq!(
        tool_calls_from_text(fenced, &offered),
        vec![("read_file".into(), "{\"path\":\"a\"}".into())]
    );
    let encoded = "{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\\\"a\\\"}\"}";
    assert_eq!(
        tool_calls_from_text(encoded, &offered),
        vec![("read_file".into(), "{\"path\":\"a\"}".into())]
    );
}

#[test]
fn several_objects_in_a_row_are_several_calls_but_one_bad_object_spoils_all() {
    let offered = vec![tool("read_file")];
    let a = "{\"name\":\"read_file\",\"arguments\":{\"path\":\"a\"}}";
    let b = "{\"name\":\"read_file\",\"arguments\":{\"path\":\"b\"}}";
    let two = format!(
        "{a}

{b}"
    );
    assert_eq!(tool_calls_from_text(&two, &offered).len(), 2);
    let bad = format!(
        "{a}
{{\"name\":\"rm\",\"arguments\":{{}}}}"
    );
    assert!(tool_calls_from_text(&bad, &offered).is_empty());
    assert!(tool_calls_from_text(&format!("{a} and then some prose"), &offered).is_empty());
}

#[tokio::test]
async fn a_stream_cut_short_is_an_error_not_a_finished_turn() {
    let base = serve_v1(|_, sock| {
        sse_head(sock);
        sse_chunk(sock, &delta(json!({"content": "par"})));
    });
    let p = LocalProvider::new(&cfg(&base)).unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    let err = p.stream_message(request(vec![]), tx).await.unwrap_err();
    assert!(matches!(err, ProviderError::StreamParse(_)), "{err}");
}

#[tokio::test]
async fn http_errors_surface_the_server_message_with_a_pull_hint() {
    let base = serve_v1(|_, sock| {
        respond(
            sock,
            "404 Not Found",
            "application/json",
            "{\"error\":{\"message\":\"model 'qwen2.5-coder:3b' not found\"}}",
        )
    });
    let p = LocalProvider::new(&cfg(&base)).unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    let err = p.stream_message(request(vec![]), tx).await.unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("not found") && msg.contains("ollama pull"),
        "{msg}"
    );
}

#[tokio::test]
async fn cancelling_mid_stream_closes_the_connection() {
    let (closed_tx, closed_rx) = std_mpsc::channel();
    let (first_tx, first_rx) = std_mpsc::channel();
    let closed_tx = Mutex::new(closed_tx);
    let first_tx = Mutex::new(first_tx);
    let base = serve_v1(move |_, sock| {
        sse_head(sock);
        sse_chunk(sock, &delta(json!({"content": "start"})));
        first_tx.lock().unwrap().send(()).unwrap();
        // Keep the stream open until the client goes away.
        sock.set_read_timeout(Some(Duration::from_millis(50)))
            .unwrap();
        let mut b = [0u8; 16];
        loop {
            match sock.read(&mut b) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => break,
            }
        }
        closed_tx.lock().unwrap().send(()).unwrap();
    });
    let p = Arc::new(LocalProvider::new(&cfg(&base)).unwrap());
    let (tx, mut rx) = mpsc::unbounded_channel();
    let task = tokio::spawn({
        let p = p.clone();
        async move { p.stream_message(request(vec![]), tx).await }
    });
    assert_eq!(
        rx.recv().await,
        Some(ProviderStreamEvent::TextDelta("start".into()))
    );
    first_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    task.abort(); // what the orchestrator does on cancel
    assert!(task.await.unwrap_err().is_cancelled());
    closed_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the server must see the connection close");
}

#[test]
fn only_loopback_is_allowed_unless_opted_in() {
    for ok in [
        "http://127.0.0.1:11434",
        "http://localhost:11434/",
        "http://[::1]:8080",
        "http://127.0.0.1:8080/v1",
    ] {
        assert!(cfg(ok).checked_base().is_ok(), "{ok}");
    }
    for bad in [
        "http://192.168.1.20:11434",
        "https://example.com",
        "http://localhost.evil.com",
        "http://127.0.0.1.evil.com:11434",
        "http://0.0.0.0:11434",
    ] {
        let err = cfg(bad).checked_base().unwrap_err();
        assert!(err.contains("allow_remote"), "{bad}: {err}");
        assert!(matches!(
            LocalProvider::new(&cfg(bad)),
            Err(ProviderError::Config(_))
        ));
    }
    assert!(cfg("not a url").checked_base().is_err());
    assert!(cfg("ftp://127.0.0.1").checked_base().is_err());
    let remote = LocalConfig {
        allow_remote: true,
        ..cfg("http://192.168.1.20:11434")
    };
    assert!(LocalProvider::new(&remote).is_ok());
}

#[test]
fn base_is_normalised_and_config_precedence_holds() {
    assert_eq!(
        cfg("http://localhost:8080/v1/").checked_base().unwrap(),
        "http://localhost:8080"
    );
    let section = AgentSection {
        local_base_url: Some("http://127.0.0.1:1".into()),
        local_model: Some("from-toml".into()),
        ..Default::default()
    };
    let c = LocalConfig::resolve(Some(&section), None, None);
    assert_eq!(
        (c.base_url.as_str(), c.model.as_str()),
        ("http://127.0.0.1:1", "from-toml")
    );
    let c = LocalConfig::resolve(Some(&section), Some("http://127.0.0.1:2"), Some("from-env"));
    assert_eq!(
        (c.base_url.as_str(), c.model.as_str()),
        ("http://127.0.0.1:2", "from-env")
    );
    let c = LocalConfig::resolve(Some(&section), Some(" "), Some(""));
    assert_eq!(c.model, "from-toml");
    let c = LocalConfig::resolve(None, None, None);
    assert_eq!(
        (c.base_url.as_str(), c.model.as_str(), c.allow_remote),
        (DEFAULT_BASE_URL, "", false)
    );
}

#[test]
fn history_maps_to_openai_messages_and_skips_thinking() {
    let mut r = request(vec![]);
    r.messages = vec![
        Message::user_text("q"),
        Message::assistant(vec![
            ContentBlock::Thinking {
                thinking: "t".into(),
                signature: "s".into(),
            },
            ContentBlock::Text {
                text: "let me look".into(),
            },
            ContentBlock::ToolUse {
                id: "c1".into(),
                name: "read_file".into(),
                input: json!({"path": "a"}),
            },
        ]),
        Message::user_tool_results(vec![ContentBlock::ToolResult {
            tool_use_id: "c1".into(),
            content: "file text".into(),
            is_error: None,
        }]),
    ];
    let m = build_request_body("m", &r)["messages"].clone();
    assert_eq!(m[2]["tool_calls"][0]["id"], "c1");
    assert_eq!(m[2]["tool_calls"][0]["function"]["name"], "read_file");
    assert_eq!(
        m[2]["tool_calls"][0]["function"]["arguments"],
        "{\"path\":\"a\"}"
    );
    assert_eq!(m[2]["content"], "let me look");
    assert_eq!(
        m[3],
        json!({"role": "tool", "tool_call_id": "c1", "content": "file text"})
    );
    assert_eq!(m.as_array().unwrap().len(), 4);
}

#[tokio::test]
async fn a_blank_model_is_refused_before_any_request() {
    let p = LocalProvider::new(&LocalConfig {
        model: " ".into(),
        ..cfg("http://127.0.0.1:1")
    })
    .unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    let err = p.stream_message(request(vec![]), tx).await.unwrap_err();
    assert!(matches!(err, ProviderError::Config(m) if m.contains("INDIE_LOCAL_MODEL")));
}

// ----- probe -----

fn ollama_server(models: &[&str], capabilities: Option<Value>) -> String {
    let tags = json!({"models": models.iter().map(|m| json!({"name": m})).collect::<Vec<_>>()});
    serve(move |req, sock| match req.path.as_str() {
        "/api/tags" => respond(sock, "200 OK", "application/json", &tags.to_string()),
        "/api/show" => {
            let body = capabilities
                .as_ref()
                .map(|c| json!({"capabilities": c}))
                .unwrap_or_else(|| json!({}));
            respond(sock, "200 OK", "application/json", &body.to_string())
        }
        _ => respond(sock, "404 Not Found", "text/plain", "no"),
    })
}

#[tokio::test]
async fn probe_ready_when_ollama_has_a_tools_model() {
    let base = ollama_server(&["qwen2.5-coder:3b"], Some(json!(["completion", "tools"])));
    let p = LocalProvider::probe(&cfg(&base)).await;
    assert_eq!(p.status, ProbeStatus::Ready, "{}", p.message);
    assert!(p.ready && p.model_present);
    assert_eq!((p.server, p.tools), (Some("ollama"), Some(true)));
    assert_eq!(p.models, vec!["qwen2.5-coder:3b"]);
    let v = serde_json::to_value(&p).unwrap();
    assert_eq!(v["status"], "ready");
}

#[tokio::test]
async fn probe_accepts_an_untagged_name_for_the_latest_tag() {
    let base = ollama_server(&["llama3:latest"], Some(json!(["tools"])));
    let c = LocalConfig {
        model: "llama3".into(),
        ..cfg(&base)
    };
    assert_eq!(LocalProvider::probe(&c).await.status, ProbeStatus::Ready);
}

#[tokio::test]
async fn probe_says_how_to_pull_a_missing_model() {
    let base = ollama_server(&["other:1b"], None);
    let p = LocalProvider::probe(&cfg(&base)).await;
    assert_eq!(p.status, ProbeStatus::ModelMissing);
    assert!(!p.ready && !p.model_present);
    assert!(
        p.message.contains("ollama pull qwen2.5-coder:3b"),
        "{}",
        p.message
    );
    assert!(p.message.contains("other:1b"));
}

#[tokio::test]
async fn probe_flags_a_model_without_tools() {
    let base = ollama_server(&["qwen2.5-coder:3b"], Some(json!(["completion"])));
    let p = LocalProvider::probe(&cfg(&base)).await;
    assert_eq!(p.status, ProbeStatus::NoToolsCapability);
    assert!(!p.ready && p.tools == Some(false));
    assert!(p.message.contains("tools"));
}

#[tokio::test]
async fn probe_old_ollama_without_capabilities_is_ready_with_unknown_tools() {
    let base = ollama_server(&["qwen2.5-coder:3b"], None);
    let p = LocalProvider::probe(&cfg(&base)).await;
    assert_eq!((p.status, p.tools), (ProbeStatus::Ready, None));
}

#[tokio::test]
async fn probe_falls_back_to_v1_models_for_other_servers() {
    let base = serve(|req, sock| match req.path.as_str() {
        "/v1/models" => respond(
            sock,
            "200 OK",
            "application/json",
            "{\"data\":[{\"id\":\"qwen2.5-coder:3b\"}]}",
        ),
        _ => respond(sock, "404 Not Found", "text/plain", "no"),
    });
    let p = LocalProvider::probe(&cfg(&base)).await;
    assert_eq!(
        (p.status, p.server),
        (ProbeStatus::Ready, Some("openai-compatible"))
    );
}

#[tokio::test]
async fn probe_not_running_and_not_allowed() {
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let p = LocalProvider::probe(&cfg(&format!("http://127.0.0.1:{port}"))).await;
    assert_eq!(p.status, ProbeStatus::NotRunning, "{}", p.message);
    assert!(p.message.contains("ollama serve"));

    let p = LocalProvider::probe(&cfg("http://192.168.1.20:11434")).await;
    assert_eq!(p.status, ProbeStatus::NotAllowed);
    assert!(p.message.contains("allow_remote"));
}

#[tokio::test]
async fn probe_with_no_model_chosen_lists_what_exists() {
    let base = ollama_server(&["a:1b"], None);
    let p = LocalProvider::probe(&LocalConfig {
        model: String::new(),
        ..cfg(&base)
    })
    .await;
    assert_eq!(p.status, ProbeStatus::ModelMissing);
    assert!(p.message.contains("local_model") && p.message.contains("a:1b"));
}

// ----- Ollama native /api/chat -----

fn ndjson(lines: &[Value]) -> String {
    lines.iter().map(|l| format!("{l}\n")).collect()
}

fn nchunk(content: &str) -> Value {
    json!({"model": "m", "message": {"role": "assistant", "content": content}, "done": false})
}

fn ndone(reason: &str) -> Value {
    json!({"model": "m", "message": {"role": "assistant", "content": ""}, "done": true,
           "done_reason": reason, "prompt_eval_count": 40, "eval_count": 7})
}

/// An Ollama that lists one model and answers every `/api/chat` with `lines`; records the chats.
fn ollama_chat(lines: Vec<Value>) -> (String, Arc<Mutex<Vec<Req>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let body = ndjson(&lines);
    let base = serve(move |req, sock| match req.path.as_str() {
        "/api/tags" => respond(
            sock,
            "200 OK",
            "application/json",
            "{\"models\":[{\"name\":\"qwen2.5-coder:3b\"}]}",
        ),
        "/api/chat" => {
            log.lock().unwrap().push(Req {
                method: req.method.clone(),
                path: req.path.clone(),
                headers: req.headers.clone(),
                body: req.body.clone(),
            });
            respond(sock, "200 OK", "application/x-ndjson", &body);
        }
        _ => respond(sock, "404 Not Found", "text/plain", "no"),
    });
    (base, seen)
}

#[tokio::test]
async fn ollama_gets_the_native_chat_with_num_ctx_and_streams_text_and_usage() {
    let (base, seen) = ollama_chat(vec![nchunk("Hel"), nchunk("lo"), ndone("stop")]);
    let events = run(&base, vec![tool("read_file")]).await;
    assert_eq!(text_of(&events), "Hello");
    assert!(events.contains(&ProviderStreamEvent::Usage(Usage {
        input_tokens: Some(40),
        output_tokens: Some(7),
        ..Default::default()
    })));
    assert_eq!(
        events.last(),
        Some(&ProviderStreamEvent::Stop(StopReason::EndTurn))
    );
    let seen = seen.lock().unwrap();
    assert_eq!(
        (seen[0].method.as_str(), seen[0].path.as_str()),
        ("POST", "/api/chat")
    );
    let body: Value = serde_json::from_str(&seen[0].body).unwrap();
    assert_eq!(body["model"], "qwen2.5-coder:3b");
    assert_eq!(body["stream"], true);
    assert_eq!(body["options"]["num_ctx"], DEFAULT_NUM_CTX);
    assert_eq!(body["options"]["num_predict"], 500);
    assert_eq!(body["messages"][1]["content"], "hi");
    assert_eq!(body["tools"][0]["function"]["name"], "read_file");
    assert!(body.get("stream_options").is_none() && body.get("max_tokens").is_none());
}

#[tokio::test]
async fn a_configured_num_ctx_is_sent() {
    let (base, seen) = ollama_chat(vec![ndone("stop")]);
    let p = LocalProvider::new(&LocalConfig {
        num_ctx: 8192,
        ..cfg(&base)
    })
    .unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    p.stream_message(request(vec![]), tx).await.unwrap();
    let body: Value = serde_json::from_str(&seen.lock().unwrap()[0].body).unwrap();
    assert_eq!(body["options"]["num_ctx"], 8192);
}

#[tokio::test]
async fn native_tool_calls_are_structured_and_end_the_turn_as_tool_use() {
    let (base, _) = ollama_chat(vec![
        json!({"message": {"role": "assistant", "content": "", "tool_calls": [
            {"function": {"name": "read_file", "arguments": {"path": "a.v"}}},
            {"id": "call_7", "function": {"name": "lint", "arguments": {}}}]}, "done": false}),
        ndone("stop"),
    ]);
    let events = run(&base, vec![tool("read_file"), tool("lint")]).await;
    let calls = calls_of(&events);
    assert_eq!(calls.len(), 2);
    assert!(calls[0].0.starts_with("local_call_"));
    assert_eq!(
        (calls[0].1.as_str(), calls[0].2.as_str()),
        ("read_file", "{\"path\":\"a.v\"}")
    );
    assert_eq!(
        (calls[1].0.as_str(), calls[1].1.as_str()),
        ("call_7", "lint")
    );
    assert_eq!(
        events.last(),
        Some(&ProviderStreamEvent::Stop(StopReason::ToolUse))
    );
}

#[tokio::test]
async fn native_json_text_and_length_stop_are_handled_like_v1() {
    let (base, _) = ollama_chat(vec![
        nchunk("{\"name\": \"read_file\", "),
        nchunk("\"arguments\": {\"path\": \"a.v\"}}"),
        ndone("stop"),
    ]);
    let events = run(&base, vec![tool("read_file")]).await;
    assert_eq!(text_of(&events), "");
    assert_eq!(calls_of(&events).len(), 1);

    let (base, _) = ollama_chat(vec![nchunk("cut o"), ndone("length")]);
    let events = run(&base, vec![]).await;
    assert_eq!(
        events.last(),
        Some(&ProviderStreamEvent::Stop(StopReason::MaxTokens))
    );
}

#[tokio::test]
async fn native_history_has_object_arguments_and_named_tool_results() {
    let mut r = request(vec![]);
    r.messages = vec![
        Message::user_text("q"),
        Message::assistant(vec![ContentBlock::ToolUse {
            id: "c1".into(),
            name: "read_file".into(),
            input: json!({"path": "a"}),
        }]),
        Message::user_tool_results(vec![ContentBlock::ToolResult {
            tool_use_id: "c1".into(),
            content: "file text".into(),
            is_error: None,
        }]),
    ];
    let m = build_native_body("m", 4096, &r)["messages"].clone();
    assert_eq!(
        m[2]["tool_calls"][0]["function"]["arguments"],
        json!({"path": "a"})
    );
    assert_eq!(
        m[3],
        json!({"role": "tool", "tool_name": "read_file", "content": "file text"})
    );
}

#[tokio::test]
async fn a_native_stream_without_done_is_an_error_and_a_server_error_line_is_reported() {
    let (base, _) = ollama_chat(vec![nchunk("par")]);
    let p = LocalProvider::new(&cfg(&base)).unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    let err = p.stream_message(request(vec![]), tx).await.unwrap_err();
    assert!(matches!(err, ProviderError::StreamParse(_)), "{err}");

    let (base, _) = ollama_chat(vec![json!({"error": "model runner crashed"})]);
    let p = LocalProvider::new(&cfg(&base)).unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    let err = p.stream_message(request(vec![]), tx).await.unwrap_err();
    assert!(err.to_string().contains("model runner crashed"), "{err}");
}

#[tokio::test]
async fn cancelling_a_native_stream_closes_the_connection() {
    let (closed_tx, closed_rx) = std_mpsc::channel();
    let (first_tx, first_rx) = std_mpsc::channel();
    let closed_tx = Mutex::new(closed_tx);
    let first_tx = Mutex::new(first_tx);
    let base = serve(move |req, sock| {
        if req.path == "/api/tags" {
            return respond(sock, "200 OK", "application/json", "{\"models\":[]}");
        }
        let _ = write!(
            sock,
            "HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\nconnection: close\r\n\r\n{}\n",
            nchunk("start")
        );
        let _ = sock.flush();
        first_tx.lock().unwrap().send(()).unwrap();
        sock.set_read_timeout(Some(Duration::from_millis(50)))
            .unwrap();
        let mut b = [0u8; 16];
        loop {
            match sock.read(&mut b) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => break,
            }
        }
        closed_tx.lock().unwrap().send(()).unwrap();
    });
    let p = Arc::new(LocalProvider::new(&cfg(&base)).unwrap());
    let (tx, mut rx) = mpsc::unbounded_channel();
    let task = tokio::spawn({
        let p = p.clone();
        async move { p.stream_message(request(vec![]), tx).await }
    });
    assert_eq!(
        rx.recv().await,
        Some(ProviderStreamEvent::TextDelta("start".into()))
    );
    first_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    closed_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the server must see the connection close");
}

#[test]
fn num_ctx_defaults_and_precedence() {
    assert_eq!(LocalConfig::default().num_ctx, 16_384);
    let s = AgentSection {
        local_num_ctx: Some(8192),
        ..Default::default()
    };
    assert_eq!(LocalConfig::resolve(Some(&s), None, None).num_ctx, 8192);
    let tiny = AgentSection {
        local_num_ctx: Some(5),
        ..Default::default()
    };
    assert_eq!(LocalConfig::resolve(Some(&tiny), None, None).num_ctx, 1024);
}

// ----- repair of tool calls written as text -----

fn schema_tool() -> ToolSpec {
    ToolSpec {
        name: "propose_edit".into(),
        description: "edit".into(),
        input_schema: json!({"type": "object", "required": ["path", "content"],
            "properties": {"path": {"type": "string"}, "content": {"type": "string"},
                           "rationale": {"type": "string"}}}),
        effect: Effect::ReadOnly,
    }
}

#[test]
fn unquoted_keys_and_raw_newlines_are_repaired_when_the_schema_accepts_them() {
    let tools = vec![schema_tool()];
    let text =
        "{name: propose_edit, arguments: {path: \"rtl/a.v\", content: \"module a;\nendmodule\n\"}}";
    let calls = tool_calls_from_text(text, &tools);
    assert_eq!(calls.len(), 1, "{calls:?}");
    let args: Value = serde_json::from_str(&calls[0].1).unwrap();
    assert_eq!(args["path"], "rtl/a.v");
    assert_eq!(args["content"], "module a;\nendmodule\n");
    // a code fence and a quoted name with a raw newline only
    let text = "```json\n{\"name\": \"propose_edit\", \"arguments\": {\"path\": \"a.v\", \"content\": \"x\ny\"}}\n```";
    assert_eq!(tool_calls_from_text(text, &tools).len(), 1);
}

#[test]
fn a_repair_that_does_not_fit_the_schema_stays_text() {
    let tools = vec![schema_tool()];
    for bad in [
        // required key missing
        "{name: propose_edit, arguments: {path: \"a.v\"}}",
        // wrong type
        "{name: propose_edit, arguments: {path: 3, content: \"x\"}}",
        // key the tool does not declare
        "{name: propose_edit, arguments: {path: \"a.v\", content: \"x\", rm: \"-rf\"}}",
        // tool not offered
        "{name: rm_rf, arguments: {path: \"a.v\", content: \"x\"}}",
        // prose around it
        "Sure! {name: propose_edit, arguments: {path: \"a.v\", content: \"x\"}}",
        // one bad object spoils the others
        "{name: propose_edit, arguments: {path: \"a.v\", content: \"x\"}} {name: propose_edit, arguments: {path: 1}}",
    ] {
        assert!(tool_calls_from_text(bad, &tools).is_empty(), "{bad}");
    }
}

// ---- cloud endpoints (OpenAI, Gemini, OpenRouter): where the API lives and which key is used

fn at(base: &str, remote: bool) -> LocalConfig {
    LocalConfig {
        base_url: base.to_string(),
        allow_remote: remote,
        ..LocalConfig::default()
    }
}

#[test]
fn openai_base_keeps_a_versioned_path_and_adds_v1_otherwise() {
    let b = |u: &str| at(u, true).openai_base().unwrap();
    assert_eq!(b("https://api.openai.com/v1"), "https://api.openai.com/v1");
    assert_eq!(b("https://api.openai.com"), "https://api.openai.com/v1");
    assert_eq!(
        b("https://openrouter.ai/api/v1/"),
        "https://openrouter.ai/api/v1"
    );
    assert_eq!(
        b("https://generativelanguage.googleapis.com/v1beta/openai/"),
        "https://generativelanguage.googleapis.com/v1beta/openai"
    );
    assert_eq!(b("http://127.0.0.1:11434"), "http://127.0.0.1:11434/v1");
}

#[test]
fn only_remote_hosts_have_a_keychain_host_and_need_allow_remote() {
    assert_eq!(at("http://127.0.0.1:11434", false).remote_host(), None);
    assert_eq!(at("http://localhost:8000/v1", false).remote_host(), None);
    assert_eq!(
        at("https://API.OpenAI.com/v1", true)
            .remote_host()
            .as_deref(),
        Some("api.openai.com")
    );
    assert!(
        at("https://api.openai.com/v1", false)
            .openai_base()
            .is_err()
    );
}

#[test]
fn endpoint_keys_are_stored_per_host() {
    use crate::keys::EndpointKeyStore;
    assert_eq!(
        EndpointKeyStore::for_host("API.openai.com").account(),
        "endpoint:api.openai.com"
    );
    assert_ne!(
        EndpointKeyStore::for_host("api.openai.com").account(),
        EndpointKeyStore::for_host("openrouter.ai").account()
    );
}

#[test]
fn the_preview_has_headers_like_the_claude_preview() {
    // The app's "What will be sent?" panel requires `headers`; without it the local preview failed.
    let p = LocalProvider::new(&cfg("http://127.0.0.1:11434")).unwrap();
    let v = p.request_preview(&request(vec![]));
    assert_eq!(v["headers"]["content-type"], "application/json");
    assert_eq!(v["url"], "http://127.0.0.1:11434/api/chat");
}
