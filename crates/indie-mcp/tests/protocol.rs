//! Drives `indie_mcp::serve` through in-memory pipes: the handshake, `tools/list`,
//! `tools/call`, refusal of unknown tools, cancellation, and "stdout carries only frames".

use std::io::{self, BufReader, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use indie_toolhost::fake::FakeHost;
use indie_toolhost::{CancelToken, Effect, ToolHost, ToolResult, ToolSpec};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(10);

// ---- pipes -------------------------------------------------------------------------------

struct PipeReader {
    rx: Receiver<Vec<u8>>,
    pending: Vec<u8>,
    pos: usize,
}

impl Read for PipeReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.pos >= self.pending.len() {
            match self.rx.recv() {
                Ok(chunk) => {
                    self.pending = chunk;
                    self.pos = 0;
                }
                Err(_) => return Ok(0), // sender dropped: end of input
            }
        }
        let n = out.len().min(self.pending.len() - self.pos);
        out[..n].copy_from_slice(&self.pending[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

/// Collects everything written and hands out complete lines.
struct PipeWriter {
    tx: Sender<String>,
    buf: Vec<u8>,
}

impl Write for PipeWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        while let Some(i) = self.buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=i).collect();
            let _ = self
                .tx
                .send(String::from_utf8(line).expect("frames are UTF-8"));
        }
        Ok(())
    }
}

// ---- host --------------------------------------------------------------------------------

/// FakeHost's `echo`/`fail` plus tools that exercise cancellation and result mapping.
#[derive(Default)]
struct TestHost {
    fake: FakeHost,
    wait_started: Mutex<Option<Sender<()>>>,
    saw_cancel: AtomicBool,
}

fn spec(name: &str, effect: Effect) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: format!("{name} tool."),
        input_schema: json!({"type": "object", "additionalProperties": false}),
        effect,
    }
}

impl ToolHost for TestHost {
    fn specs(&self) -> Vec<ToolSpec> {
        let mut s = self.fake.specs();
        s.push(spec("wait", Effect::RunsTools));
        s.push(spec("design_fail", Effect::RunsTools));
        s.push(spec("propose", Effect::ProposesChanges));
        s.push(spec("boom", Effect::ReadOnly));
        s
    }

    fn call(&self, name: &str, input: &Value, cancel: &CancelToken) -> ToolResult {
        match name {
            "wait" => {
                if let Some(tx) = self.wait_started.lock().unwrap().as_ref() {
                    let _ = tx.send(());
                }
                while !cancel.is_cancelled() {
                    std::thread::sleep(Duration::from_millis(5));
                }
                self.saw_cancel.store(true, Ordering::SeqCst);
                ToolResult::error("cancelled")
            }
            "design_fail" => ToolResult::ok("[FAILED] 2 errors").with_data(json!({"ok": false})),
            "propose" => ToolResult::ok("--- a\n+++ b\n-old\n+new\n")
                .with_data(json!({"path": "a.v", "new_content": "new"})),
            "boom" => panic!("tool bug"),
            _ => self.fake.call(name, input, cancel),
        }
    }
}

// ---- client ------------------------------------------------------------------------------

struct Client {
    host: Arc<TestHost>,
    tx: Option<Sender<Vec<u8>>>,
    rx: Receiver<String>,
    server: Option<JoinHandle<io::Result<()>>>,
    seen: Vec<Value>,
}

impl Client {
    fn start() -> Self {
        let host = Arc::new(TestHost::default());
        let (in_tx, in_rx) = mpsc::channel();
        let (out_tx, out_rx) = mpsc::channel();
        let reader = BufReader::new(PipeReader {
            rx: in_rx,
            pending: Vec::new(),
            pos: 0,
        });
        let writer = PipeWriter {
            tx: out_tx,
            buf: Vec::new(),
        };
        let h: Arc<dyn ToolHost> = host.clone();
        let server = std::thread::spawn(move || indie_mcp::serve(h, reader, writer));
        Client {
            host,
            tx: Some(in_tx),
            rx: out_rx,
            server: Some(server),
            seen: Vec::new(),
        }
    }

    fn send_raw(&self, line: &str) {
        let mut bytes = line.as_bytes().to_vec();
        bytes.push(b'\n');
        self.tx.as_ref().unwrap().send(bytes).unwrap();
    }

    fn send(&self, msg: Value) {
        self.send_raw(&msg.to_string());
    }

    fn request(&self, id: impl Into<Value>, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "id": id.into(), "method": method, "params": params}));
    }

    fn notify(&self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    /// Next frame from the server. Every frame must be a valid JSON-RPC 2.0 message.
    fn recv(&mut self) -> Value {
        let line = self.rx.recv_timeout(WAIT).expect("server sent no frame");
        check_frame(&line, &mut self.seen)
    }

    /// Sends a request and returns its response (the next frame; callers keep one request
    /// in flight at a time unless a test says otherwise).
    fn call(&mut self, id: i64, method: &str, params: Value) -> Value {
        self.request(id, method, params);
        let r = self.recv();
        assert_eq!(r["id"], json!(id), "unexpected frame {r}");
        r
    }

    fn call_tool(&mut self, id: i64, name: &str, args: Value) -> Value {
        self.call(id, "tools/call", json!({"name": name, "arguments": args}))
    }

    /// Closes stdin, waits for `serve` to return, and returns every frame still queued.
    fn finish(mut self) -> Vec<Value> {
        drop(self.tx.take());
        let result = self.server.take().unwrap().join().expect("serve panicked");
        result.expect("serve returned an error");
        let mut seen = std::mem::take(&mut self.seen);
        while let Ok(line) = self.rx.try_recv() {
            check_frame(&line, &mut seen);
        }
        seen
    }
}

/// A line on stdout must be exactly one JSON-RPC 2.0 message.
fn check_frame(line: &str, seen: &mut Vec<Value>) -> Value {
    assert!(line.ends_with('\n'), "frame not newline-terminated");
    assert!(
        !line[..line.len() - 1].contains('\n'),
        "embedded newline in frame"
    );
    let v: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("not JSON ({e}): {line}"));
    assert_eq!(v["jsonrpc"], "2.0", "not JSON-RPC 2.0: {line}");
    let is_response = v.get("result").is_some() ^ v.get("error").is_some();
    let is_notification = v.get("method").is_some() && v.get("id").is_none();
    assert!(
        (is_response && v.get("id").is_some()) || is_notification,
        "neither a response nor a notification: {line}"
    );
    seen.push(v.clone());
    v
}

fn text(result: &Value) -> &str {
    result["result"]["content"][0]["text"].as_str().unwrap()
}

// ---- tests -------------------------------------------------------------------------------

#[test]
fn legacy_handshake_list_and_call() {
    let mut c = Client::start();
    let r = c.call(
        1,
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {},
               "clientInfo": {"name": "t", "version": "0"}}),
    );
    assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(r["result"]["serverInfo"]["name"], "indie");
    assert!(r["result"]["capabilities"]["tools"].is_object());
    assert!(r["result"].get("resultType").is_none());
    c.notify("notifications/initialized", json!({}));

    let r = c.call(2, "tools/list", json!({}));
    let tools = r["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        ["echo", "fail", "wait", "design_fail", "propose", "boom"]
    );
    let echo = &tools[0];
    assert_eq!(echo["inputSchema"]["type"], "object");
    assert_eq!(echo["annotations"]["readOnlyHint"], true);
    let propose = tools.iter().find(|t| t["name"] == "propose").unwrap();
    assert!(
        propose["description"]
            .as_str()
            .unwrap()
            .contains("never writes files")
    );

    let r = c.call_tool(3, "echo", json!({"text": "hello"}));
    assert_eq!(text(&r), "hello");
    assert_eq!(r["result"]["isError"], false);
    assert_eq!(c.host.fake.calls(), 1);

    // A tool that fails is a tool error, not a protocol error.
    let r = c.call_tool(4, "fail", json!({}));
    assert!(r.get("error").is_none());
    assert_eq!(r["result"]["isError"], true);

    // Unsupported version in `initialize`: the server offers its own.
    let r = c.call(5, "initialize", json!({"protocolVersion": "1999-01-01"}));
    assert_eq!(r["result"]["protocolVersion"], "2025-11-25");

    let r = c.call(6, "ping", Value::Null);
    assert_eq!(r["result"], json!({}));
    c.finish();
}

#[test]
fn modern_requests_carry_their_version_and_get_result_type() {
    let mut c = Client::start();
    let meta = json!({"_meta": {
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {}}});
    let r = c.call(1, "server/discover", meta.clone());
    assert_eq!(r["result"]["resultType"], "complete");
    assert!(
        r["result"]["supportedVersions"]
            .as_array()
            .unwrap()
            .contains(&json!("2026-07-28"))
    );
    assert_eq!(
        r["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "indie"
    );

    let r = c.call(2, "tools/list", meta.clone());
    assert_eq!(r["result"]["resultType"], "complete");
    assert_eq!(r["result"]["tools"].as_array().unwrap().len(), 6);

    let mut params = meta.clone();
    params["name"] = json!("echo");
    params["arguments"] = json!({"text": "x"});
    let r = c.call(3, "tools/call", params);
    assert_eq!(r["result"]["resultType"], "complete");
    assert_eq!(text(&r), "x");

    let r = c.call(
        4,
        "tools/list",
        json!({"_meta": {"io.modelcontextprotocol/protocolVersion": "1900-01-01"}}),
    );
    assert_eq!(r["error"]["code"], -32022);
    assert_eq!(r["error"]["data"]["requested"], "1900-01-01");
    assert!(
        r["error"]["data"]["supported"]
            .as_array()
            .unwrap()
            .contains(&json!("2026-07-28"))
    );
    c.finish();
}

#[test]
fn unknown_tools_are_refused_and_never_reach_the_host() {
    let mut c = Client::start();
    for (i, name) in ["rm_rf", "ECHO", "../echo", ""].iter().enumerate() {
        let r = c.call_tool(i as i64 + 1, name, json!({}));
        assert_eq!(r["error"]["code"], -32602, "{r}");
        assert!(
            r["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Unknown tool")
        );
    }
    assert_eq!(
        c.host.fake.calls(),
        0,
        "the host must not see undeclared names"
    );

    // Malformed calls.
    let r = c.call(10, "tools/call", json!({}));
    assert_eq!(r["error"]["code"], -32602);
    let r = c.call(11, "tools/call", json!({"name": "echo", "arguments": [1]}));
    assert_eq!(r["error"]["code"], -32602);
    assert_eq!(c.host.fake.calls(), 0);
    c.finish();
}

#[test]
fn cancellation_cancels_the_token_and_sends_no_response() {
    let mut c = Client::start();
    let (started_tx, started_rx) = mpsc::channel();
    *c.host.wait_started.lock().unwrap() = Some(started_tx);

    c.request(7, "tools/call", json!({"name": "wait", "arguments": {}}));
    started_rx.recv_timeout(WAIT).expect("wait never started");
    assert!(!c.host.saw_cancel.load(Ordering::SeqCst));

    // Cancelling an unknown id is ignored.
    c.notify("notifications/cancelled", json!({"requestId": 999}));
    // The server still answers other requests while a call is running.
    let r = c.call(8, "ping", Value::Null);
    assert_eq!(r["result"], json!({}));

    c.notify(
        "notifications/cancelled",
        json!({"requestId": 7, "reason": "user pressed stop"}),
    );
    let deadline = std::time::Instant::now() + WAIT;
    while !c.host.saw_cancel.load(Ordering::SeqCst) {
        assert!(
            std::time::Instant::now() < deadline,
            "token was not cancelled"
        );
        std::thread::sleep(Duration::from_millis(5));
    }

    // The ping after the cancel proves ordering; then the cancelled id must be silent.
    let r = c.call(9, "ping", Value::Null);
    assert_eq!(r["result"], json!({}));
    let frames = c.finish();
    assert!(
        frames.iter().all(|f| f["id"] != json!(7)),
        "a cancelled request must get no response: {frames:?}"
    );
}

#[test]
fn closing_stdin_cancels_running_calls_and_serve_returns() {
    let c = Client::start();
    let (started_tx, started_rx) = mpsc::channel();
    *c.host.wait_started.lock().unwrap() = Some(started_tx);
    c.request(1, "tools/call", json!({"name": "wait", "arguments": {}}));
    started_rx.recv_timeout(WAIT).unwrap();
    let host = Arc::clone(&c.host);
    c.finish(); // would hang if the running call were not cancelled
    assert!(host.saw_cancel.load(Ordering::SeqCst));
}

#[test]
fn duplicate_ids_in_flight_are_rejected() {
    let mut c = Client::start();
    let (started_tx, started_rx) = mpsc::channel();
    *c.host.wait_started.lock().unwrap() = Some(started_tx);
    c.request(1, "tools/call", json!({"name": "wait", "arguments": {}}));
    started_rx.recv_timeout(WAIT).unwrap();
    let r = c.call(1, "tools/call", json!({"name": "wait", "arguments": {}}));
    assert_eq!(r["error"]["code"], -32600);
    c.notify("notifications/cancelled", json!({"requestId": 1}));
    c.finish();
}

#[test]
fn design_failures_are_not_errors_and_say_so() {
    let mut c = Client::start();
    let r = c.call_tool(1, "design_fail", json!({}));
    assert_eq!(r["result"]["isError"], false);
    assert_eq!(r["result"]["structuredContent"], json!({"ok": false}));
    let t = text(&r);
    assert!(t.contains("[FAILED]") && t.contains("isError=false"), "{t}");
    c.finish();
}

#[test]
fn proposals_are_text_only() {
    let mut c = Client::start();
    let r = c.call_tool(1, "propose", json!({}));
    assert!(text(&r).contains("+new"));
    assert!(r["result"].get("structuredContent").is_none());
    c.finish();
}

#[test]
fn a_panicking_tool_is_an_error_and_the_server_survives() {
    let mut c = Client::start();
    let r = c.call_tool(1, "boom", json!({}));
    assert_eq!(r["error"]["code"], -32603);
    let r = c.call_tool(2, "echo", json!({"text": "still here"}));
    assert_eq!(text(&r), "still here");
    c.finish();
}

#[test]
fn stdout_carries_only_json_rpc_frames_even_for_garbage_input() {
    let mut c = Client::start();
    c.send_raw("this is not json");
    let r = c.recv();
    assert_eq!(r["error"]["code"], -32700);
    assert_eq!(r["id"], Value::Null);

    c.send_raw("[{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}]");
    assert_eq!(c.recv()["error"]["code"], -32600);

    c.send_raw("{\"jsonrpc\":\"2.0\",\"id\":1}");
    assert_eq!(c.recv()["error"]["code"], -32600);

    c.send_raw("{\"jsonrpc\":\"2.0\",\"id\":null,\"method\":\"ping\"}");
    assert_eq!(c.recv()["error"]["code"], -32600);

    let r = c.call(2, "resources/list", json!({}));
    assert_eq!(r["error"]["code"], -32601);

    // Blank lines, CRLF endings, unknown notifications and stray responses produce nothing.
    c.send_raw("");
    c.send_raw("   ");
    c.notify("notifications/roots/list_changed", json!({}));
    c.send(json!({"jsonrpc": "2.0", "id": 5, "result": {}}));
    c.send_raw("{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"ping\"}\r");
    let r = c.recv();
    assert_eq!(r["id"], 3);

    // A very large result stays on one line.
    let big = "x\n\"y\"\t".repeat(50_000);
    let r = c.call_tool(4, "echo", json!({"text": big}));
    assert_eq!(text(&r).len(), big.len());

    let frames = c.finish();
    assert_eq!(frames.len(), 7);
}
