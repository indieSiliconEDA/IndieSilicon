//! A tiny [`ToolHost`] for testing clients (agent, MCP) without the real tool layer.
//! Enabled with the `test-util` feature.

use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

use crate::{CancelToken, Effect, ToolHost, ToolResult, ToolSpec};

/// Tools: `echo` (returns `input.text`) and `fail` (always an error). Counts calls that
/// reach it, so tests can prove the allowlist stopped a call before the host ran.
#[derive(Debug, Default)]
pub struct FakeHost {
    calls: AtomicUsize,
}

impl FakeHost {
    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl ToolHost for FakeHost {
    fn specs(&self) -> Vec<ToolSpec> {
        vec![
            ToolSpec {
                name: "echo".into(),
                description: "Returns the given text unchanged.".into(),
                input_schema: json!({
                    "type": "object",
                    "properties": {"text": {"type": "string"}},
                    "required": ["text"],
                    "additionalProperties": false
                }),
                effect: Effect::ReadOnly,
            },
            ToolSpec {
                name: "fail".into(),
                description: "Always fails. For testing error handling.".into(),
                input_schema: json!({"type": "object", "additionalProperties": false}),
                effect: Effect::ReadOnly,
            },
        ]
    }

    fn call(&self, name: &str, input: &Value, _cancel: &CancelToken) -> ToolResult {
        self.calls.fetch_add(1, Ordering::SeqCst);
        match name {
            "echo" => match input.get("text").and_then(Value::as_str) {
                Some(t) => ToolResult::ok(t),
                None => ToolResult::error("echo: missing string field 'text'"),
            },
            "fail" => ToolResult::error("fail: this tool always fails"),
            other => ToolResult::error(format!("unknown tool {other}")),
        }
    }
}
