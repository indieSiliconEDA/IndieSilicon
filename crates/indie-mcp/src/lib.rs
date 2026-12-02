//! MCP server exposing a [`ToolHost`] over stdio (ADR-006, ADR-011).
//!
//! [`serve`] speaks newline-delimited JSON-RPC 2.0. It is dual-era: it answers the
//! `initialize` handshake of the 2024-11-05 to 2025-11-25 revisions and the stateless
//! per-request `_meta` / `server/discover` style of 2026-07-28.
//!
//! Rules this crate keeps:
//! * Tools run **only** through [`call_allowlisted`]. A name the host did not declare gets a
//!   JSON-RPC error and never reaches the host.
//! * The server never applies edits. `ProposesChanges` tools return their diff as text.
//! * stdout carries protocol frames and nothing else. Diagnostics go to stderr.
//! * `notifications/cancelled` cancels the running call's [`CancelToken`], and no response is
//!   sent for a cancelled request.

mod tools;

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, MutexGuard};

use indie_toolhost::{CancelToken, ToolHost, call_allowlisted};
use serde_json::{Map, Value, json};

/// Protocol revisions that use the `initialize` handshake, newest first.
pub const LEGACY_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// Protocol revisions that carry the version in every request's `_meta`.
pub const MODERN_VERSIONS: &[&str] = &["2026-07-28"];

const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

/// How many tool calls may run at once. More than this are refused, not queued.
const MAX_IN_FLIGHT: usize = 8;

const INSTRUCTIONS: &str = "IndieSilicon tools for the open project: read its files and run \
records, lint, simulate and synthesize the design, run cocotb tests, formal and equivalence \
checks, read waveforms and coverage, and propose edits. A run that finds design problems \
(lint, simulation, test, formal or equivalence) is a normal result (isError false, text says \
[FAILED]); isError true means the tool could not run or was cancelled. propose_edit never \
writes: it returns a diff that you apply yourself with your own editing tools.";

// JSON-RPC error codes.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;
const UNSUPPORTED_VERSION: i64 = -32022;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

struct Shared<W> {
    out: Mutex<W>,
    /// Running `tools/call`s by request id (the id's JSON text), so a cancellation can find
    /// the token.
    in_flight: Mutex<HashMap<String, CancelToken>>,
}

impl<W: Write> Shared<W> {
    /// Writes one frame: one line, flushed.
    fn send(&self, msg: &Value) -> io::Result<()> {
        let mut line = serde_json::to_string(msg).map_err(io::Error::other)?;
        line.push('\n');
        let mut out = lock(&self.out);
        out.write_all(line.as_bytes())?;
        out.flush()
    }

    fn reply(&self, id: &Value, result: Value) {
        self.log_err(self.send(&json!({"jsonrpc": "2.0", "id": id, "result": result})));
    }

    fn fail(&self, id: &Value, code: i64, message: &str, data: Option<Value>) {
        let mut error = json!({"code": code, "message": message});
        if let Some(d) = data {
            error["data"] = d;
        }
        self.log_err(self.send(&json!({"jsonrpc": "2.0", "id": id, "error": error})));
    }

    fn log_err(&self, r: io::Result<()>) {
        if let Err(e) = r {
            eprintln!("indie-mcp: cannot write to the client: {e}");
        }
    }
}

type Scope<'scope, 'env> = &'scope std::thread::Scope<'scope, 'env>;

/// Serves MCP on `reader`/`writer` until `reader` reaches end of input (the client closed
/// stdin). Calls still running at that point are cancelled and waited for.
///
/// Only an I/O error reading input ends the loop with `Err`; every protocol problem is
/// answered with a JSON-RPC error and the loop continues.
pub fn serve<R, W>(host: Arc<dyn ToolHost>, mut reader: R, writer: W) -> io::Result<()>
where
    R: BufRead,
    W: Write + Send,
{
    let shared = Shared {
        out: Mutex::new(writer),
        in_flight: Mutex::new(HashMap::new()),
    };
    let host = &host;
    let shared = &shared;
    std::thread::scope(|scope| {
        let mut buf = String::new();
        let outcome = loop {
            buf.clear();
            match reader.read_line(&mut buf) {
                Ok(0) => break Ok(()),
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                    // Not UTF-8. Answer with a parse error and keep going.
                    shared.fail(&Value::Null, PARSE_ERROR, "input is not valid UTF-8", None);
                    continue;
                }
                Err(e) => break Err(e),
            }
            let line = buf.trim();
            if line.is_empty() {
                continue;
            }
            handle_line(line, host, shared, scope);
        };
        // The client is gone (or input failed): stop whatever is still running.
        for token in lock(&shared.in_flight).values() {
            token.cancel();
        }
        outcome
    })
}

fn handle_line<'scope, 'env, W>(
    line: &str,
    host: &'env Arc<dyn ToolHost>,
    shared: &'env Shared<W>,
    scope: Scope<'scope, 'env>,
) where
    W: Write + Send,
{
    let msg: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("indie-mcp: ignoring unparseable input: {e}");
            shared.fail(
                &Value::Null,
                PARSE_ERROR,
                &format!("parse error: {e}"),
                None,
            );
            return;
        }
    };
    let Some(obj) = msg.as_object() else {
        shared.fail(
            &Value::Null,
            INVALID_REQUEST,
            "expected a single JSON-RPC message object (batches are not supported)",
            None,
        );
        return;
    };
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        // A response to a request we never sent, or junk.
        if obj.contains_key("result") || obj.contains_key("error") {
            eprintln!("indie-mcp: ignoring an unexpected response from the client");
        } else {
            shared.fail(&Value::Null, INVALID_REQUEST, "missing method", None);
        }
        return;
    };
    let params = obj.get("params").cloned().unwrap_or(Value::Null);

    let Some(id) = obj.get("id") else {
        handle_notification(method, &params, shared);
        return;
    };
    if !(id.is_string() || id.is_i64() || id.is_u64()) {
        shared.fail(
            &Value::Null,
            INVALID_REQUEST,
            "request id must be a string or an integer",
            None,
        );
        return;
    }
    handle_request(method, id, &params, host, shared, scope);
}

fn handle_notification<W: Write>(method: &str, params: &Value, shared: &Shared<W>) {
    // `notifications/initialized`, progress, roots changes, and anything else need no action.
    // Notifications never get a response.
    if method != "notifications/cancelled" {
        return;
    }
    let Some(request_id) = params.get("requestId") else {
        return;
    };
    let reason = params.get("reason").and_then(Value::as_str).unwrap_or("");
    match lock(&shared.in_flight).get(&request_id.to_string()) {
        Some(token) => {
            eprintln!("indie-mcp: cancelling request {request_id} {reason}");
            token.cancel();
        }
        // Unknown or finished: the spec says to ignore it.
        None => eprintln!("indie-mcp: cancel for unknown request {request_id}"),
    }
}

/// The protocol version a request declares in `_meta`, if any.
fn declared_version(params: &Value) -> Option<&str> {
    params.get("_meta")?.get(META_VERSION)?.as_str()
}

fn is_modern(params: &Value) -> bool {
    declared_version(params).is_some_and(|v| MODERN_VERSIONS.contains(&v))
}

fn all_versions() -> Vec<&'static str> {
    MODERN_VERSIONS
        .iter()
        .chain(LEGACY_VERSIONS)
        .copied()
        .collect()
}

fn server_info() -> Value {
    json!({
        "name": "indie",
        "title": "IndieSilicon",
        "version": env!("CARGO_PKG_VERSION"),
    })
}

/// Adds `resultType` (modern requests only; older clients never asked for it).
fn finish(mut result: Value, modern: bool) -> Value {
    if modern && let Some(o) = result.as_object_mut() {
        o.insert("resultType".into(), json!("complete"));
    }
    result
}

fn handle_request<'scope, 'env, W>(
    method: &str,
    id: &Value,
    params: &Value,
    host: &'env Arc<dyn ToolHost>,
    shared: &'env Shared<W>,
    scope: Scope<'scope, 'env>,
) where
    W: Write + Send,
{
    if let Some(v) = declared_version(params)
        && !MODERN_VERSIONS.contains(&v)
        && !LEGACY_VERSIONS.contains(&v)
    {
        shared.fail(
            id,
            UNSUPPORTED_VERSION,
            "Unsupported protocol version",
            Some(json!({"supported": all_versions(), "requested": v})),
        );
        return;
    }
    let modern = is_modern(params);

    match method {
        "initialize" => {
            let Some(requested) = params.get("protocolVersion").and_then(Value::as_str) else {
                shared.fail(id, INVALID_PARAMS, "initialize needs protocolVersion", None);
                return;
            };
            // Echo the client's version if we speak it, else offer our newest legacy one.
            let version = LEGACY_VERSIONS
                .iter()
                .find(|v| **v == requested)
                .unwrap_or(&LEGACY_VERSIONS[0]);
            shared.reply(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": server_info(),
                    "instructions": INSTRUCTIONS,
                }),
            );
        }
        "server/discover" => shared.reply(
            id,
            finish(
                json!({
                    "supportedVersions": all_versions(),
                    "capabilities": {"tools": {"listChanged": false}},
                    "_meta": {META_SERVER_INFO: server_info()},
                    "instructions": INSTRUCTIONS,
                }),
                modern,
            ),
        ),
        "ping" => shared.reply(id, finish(json!({}), modern)),
        "tools/list" => {
            let tools: Vec<Value> = host.specs().iter().map(tools::tool_json).collect();
            shared.reply(id, finish(json!({"tools": tools}), modern));
        }
        "tools/call" => start_call(id, params, modern, host, shared, scope),
        other => shared.fail(
            id,
            METHOD_NOT_FOUND,
            &format!("method not found: {other}"),
            None,
        ),
    }
}

fn start_call<'scope, 'env, W>(
    id: &Value,
    params: &Value,
    modern: bool,
    host: &'env Arc<dyn ToolHost>,
    shared: &'env Shared<W>,
    scope: Scope<'scope, 'env>,
) where
    W: Write + Send,
{
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        shared.fail(id, INVALID_PARAMS, "tools/call needs a tool name", None);
        return;
    };
    let arguments = match params.get("arguments") {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(v @ Value::Object(_)) => v.clone(),
        Some(_) => {
            shared.fail(id, INVALID_PARAMS, "arguments must be an object", None);
            return;
        }
    };
    let specs = host.specs();
    let Some(spec) = specs.iter().find(|s| s.name == name) else {
        // Refused here, so the host never sees an undeclared name. `call_allowlisted` below
        // enforces the same rule again for declared ones.
        let names: Vec<&str> = specs.iter().map(|s| s.name.as_str()).collect();
        shared.fail(
            id,
            INVALID_PARAMS,
            &format!(
                "Unknown tool: {name}. Available tools: {}",
                names.join(", ")
            ),
            None,
        );
        return;
    };
    let effect = spec.effect;

    let key = id.to_string();
    let cancel = CancelToken::new();
    {
        let mut in_flight = lock(&shared.in_flight);
        if in_flight.contains_key(&key) {
            drop(in_flight);
            shared.fail(
                id,
                INVALID_REQUEST,
                "a request with this id is already running",
                None,
            );
            return;
        }
        if in_flight.len() >= MAX_IN_FLIGHT {
            drop(in_flight);
            shared.fail(
                id,
                INTERNAL_ERROR,
                "too many tool calls running at once; wait for one to finish",
                None,
            );
            return;
        }
        in_flight.insert(key.clone(), cancel.clone());
    }

    let (id, name) = (id.clone(), name.to_string());
    scope.spawn(move || {
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            call_allowlisted(host.as_ref(), &name, &arguments, &cancel)
        }));
        // Remove the entry and read the flag under one lock, so a cancel that arrives now
        // either lands before this (no response) or finds nothing (response sent).
        let cancelled = {
            let mut in_flight = lock(&shared.in_flight);
            in_flight.remove(&key);
            cancel.is_cancelled()
        };
        if cancelled {
            // The spec asks servers not to answer a cancelled request.
            return;
        }
        match outcome {
            Ok(result) => {
                shared.reply(&id, finish(tools::call_result_json(effect, result), modern))
            }
            Err(_) => {
                eprintln!("indie-mcp: tool {name} panicked");
                shared.fail(&id, INTERNAL_ERROR, &format!("tool {name} crashed"), None);
            }
        }
    });
}
