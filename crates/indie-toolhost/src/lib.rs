//! The tool contract between IndieSilicon and any AI agent (ADR-005, ADR-006).
//!
//! A [`ToolHost`] exposes a fixed list of [`ToolSpec`]s. Clients (the built-in agent,
//! the MCP server, the desktop app) invoke tools **only** through [`call_allowlisted`],
//! which refuses any name the host didn't declare before the host sees the call.
//! No tool writes files: changes are returned as [`ProposedEdit`]s that a human applies
//! with [`edit::apply_edit`].
//!
//! This crate is frozen after W0. Change it only through a contracts task.

pub mod edit;
#[cfg(any(test, feature = "test-util"))]
pub mod fake;
pub mod paths;

pub use indie_exec::CancelToken;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What a tool may do. There is deliberately no variant for writing files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Reads project files or run records.
    ReadOnly,
    /// Runs EDA tools (lint, sim, synth, ...). May create run directories under `runs/`.
    RunsTools,
    /// Returns [`ProposedEdit`]s in [`ToolResult::data`]; never touches the disk.
    ProposesChanges,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    /// snake_case, unique within a host.
    pub name: String,
    /// Written for the model: what it does, when to use it, what it doesn't do.
    pub description: String,
    /// JSON Schema for the input object.
    pub input_schema: Value,
    pub effect: Effect,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolResult {
    /// Text the model sees. Keep it under ~20 KB; truncate with an explicit marker.
    pub content: String,
    pub is_error: bool,
    /// Structured payload for UIs (run records, proposed edits, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl ToolResult {
    pub fn ok(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: false,
            data: None,
        }
    }

    pub fn error(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: true,
            data: None,
        }
    }

    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }
}

/// A set of tools an agent may call.
pub trait ToolHost: Send + Sync {
    fn specs(&self) -> Vec<ToolSpec>;

    /// Runs one tool. Called only by [`call_allowlisted`]; implementations still validate
    /// their input and must never panic on bad input.
    fn call(&self, name: &str, input: &Value, cancel: &CancelToken) -> ToolResult;
}

/// The only way clients may invoke a tool. Refuses any `name` not present in
/// `host.specs()` **before** `host.call` runs.
pub fn call_allowlisted(
    host: &dyn ToolHost,
    name: &str,
    input: &Value,
    cancel: &CancelToken,
) -> ToolResult {
    if !host.specs().iter().any(|s| s.name == name) {
        return ToolResult::error(format!(
            "refused: '{name}' is not an available tool. Use only the tools you were given."
        ));
    }
    host.call(name, input, cancel)
}

/// A change proposed by an agent. Clients show `unified_diff` and apply it only after
/// a human approves, via [`edit::apply_edit`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedEdit {
    /// Project-relative, '/'-separated.
    pub path: String,
    /// sha256 (hex) of the file when the edit was proposed; `None` for a new file.
    pub original_sha256: Option<String>,
    pub new_content: String,
    pub unified_diff: String,
    pub rationale: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeHost;
    use serde_json::json;

    #[test]
    fn unknown_tool_is_refused_before_the_host_runs() {
        let host = FakeHost::default();
        let r = call_allowlisted(&host, "rm_rf", &json!({}), &CancelToken::new());
        assert!(r.is_error);
        assert!(r.content.contains("refused"));
        assert_eq!(host.calls(), 0, "host.call must not run for unknown tools");
    }

    #[test]
    fn known_tools_are_forwarded() {
        let host = FakeHost::default();
        let r = call_allowlisted(&host, "echo", &json!({"text": "hi"}), &CancelToken::new());
        assert!(!r.is_error);
        assert_eq!(r.content, "hi");
        let r = call_allowlisted(&host, "fail", &json!({}), &CancelToken::new());
        assert!(r.is_error);
        assert_eq!(host.calls(), 2);
    }

    #[test]
    fn tool_result_json_omits_empty_data() {
        let v = serde_json::to_value(ToolResult::ok("x")).unwrap();
        assert_eq!(v, json!({"content": "x", "is_error": false}));
    }
}
