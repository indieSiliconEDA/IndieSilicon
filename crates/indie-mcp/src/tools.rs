//! Maps `ToolSpec` / `ToolResult` to MCP `tools/list` and `tools/call` JSON.

use indie_toolhost::{Effect, ToolResult, ToolSpec};
use serde_json::{Value, json};

const RUNS_TOOLS_NOTE: &str = "Runs the real EDA tool and writes a run record under runs/. \
A design that fails (lint errors, failing testbench) is a normal result: isError is false and \
the text says [FAILED]. isError is true only when the tool could not run or was cancelled.";

const PROPOSES_NOTE: &str = "This tool never writes files. It returns the proposed change as a \
unified diff in text. Apply it yourself with your own file-editing tools, under your own \
permission rules.";

/// One entry of the `tools/list` result.
pub fn tool_json(spec: &ToolSpec) -> Value {
    let description = match spec.effect {
        Effect::ReadOnly => spec.description.clone(),
        Effect::RunsTools => format!("{} {RUNS_TOOLS_NOTE}", spec.description),
        Effect::ProposesChanges => format!("{} {PROPOSES_NOTE}", spec.description),
    };
    // MCP requires an object schema; a host that declares anything else gets an open object.
    let input_schema = if spec.input_schema.get("type").and_then(Value::as_str) == Some("object") {
        spec.input_schema.clone()
    } else {
        json!({"type": "object"})
    };
    // No tool in the contract writes project files, so none is destructive. Annotations are
    // hints only; the allowlist and the host enforce the real limits.
    let annotations = match spec.effect {
        Effect::ReadOnly | Effect::ProposesChanges => json!({
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false,
        }),
        Effect::RunsTools => json!({
            "readOnlyHint": false,
            "destructiveHint": false,
            "openWorldHint": false,
        }),
    };
    json!({
        "name": spec.name,
        "description": description,
        "inputSchema": input_schema,
        "annotations": annotations,
    })
}

/// The `tools/call` result for a finished tool.
///
/// * `isError` mirrors `ToolResult::is_error`. A run that finds design problems is not an
///   error (1B's convention); the text says so.
/// * `data` becomes `structuredContent` when it is a JSON object (older protocol versions
///   require an object); any other shape is appended to the text instead. Tools that propose
///   changes get text only: the diff is already in the text, and the full new file contents
///   in `data` would only invite blind application.
pub fn call_result_json(effect: Effect, result: ToolResult) -> Value {
    let ToolResult {
        mut content,
        is_error,
        data,
    } = result;

    let design_failed = !is_error
        && data
            .as_ref()
            .and_then(|d| d.get("ok"))
            .and_then(Value::as_bool)
            == Some(false);
    if design_failed {
        content.push_str(
            "\n\n(The design check failed. This is reported as a normal result with \
isError=false; isError is true only when the tool could not run.)",
        );
    }

    let mut structured = None;
    if effect != Effect::ProposesChanges {
        match data {
            Some(d @ Value::Object(_)) => structured = Some(d),
            Some(other) => {
                content.push_str("\n\n");
                content.push_str(&other.to_string());
            }
            None => {}
        }
    }

    let mut out = json!({
        "content": [{"type": "text", "text": content}],
        "isError": is_error,
    });
    if let Some(s) = structured {
        out["structuredContent"] = s;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(effect: Effect) -> ToolSpec {
        ToolSpec {
            name: "t".into(),
            description: "does t.".into(),
            input_schema: json!({"type": "object"}),
            effect,
        }
    }

    #[test]
    fn descriptions_and_hints_follow_the_effect() {
        let ro = tool_json(&spec(Effect::ReadOnly));
        assert_eq!(ro["description"], "does t.");
        assert_eq!(ro["annotations"]["readOnlyHint"], true);

        let run = tool_json(&spec(Effect::RunsTools));
        assert!(run["description"].as_str().unwrap().contains("isError"));
        assert_eq!(run["annotations"]["readOnlyHint"], false);
        assert_eq!(run["annotations"]["destructiveHint"], false);

        let prop = tool_json(&spec(Effect::ProposesChanges));
        assert!(
            prop["description"]
                .as_str()
                .unwrap()
                .contains("never writes files")
        );
    }

    #[test]
    fn non_object_schema_is_replaced() {
        let mut s = spec(Effect::ReadOnly);
        s.input_schema = json!(true);
        assert_eq!(tool_json(&s)["inputSchema"], json!({"type": "object"}));
    }

    #[test]
    fn structured_content_only_for_objects() {
        let r = call_result_json(
            Effect::ReadOnly,
            ToolResult::ok("hi").with_data(json!({"a": 1})),
        );
        assert_eq!(r["structuredContent"], json!({"a": 1}));
        assert_eq!(r["isError"], false);

        let r = call_result_json(Effect::ReadOnly, ToolResult::ok("hi").with_data(json!([1])));
        assert!(r.get("structuredContent").is_none());
        assert!(r["content"][0]["text"].as_str().unwrap().ends_with("[1]"));
    }

    #[test]
    fn proposals_carry_no_structured_content() {
        let r = call_result_json(
            Effect::ProposesChanges,
            ToolResult::ok("diff").with_data(json!({"new_content": "x"})),
        );
        assert!(r.get("structuredContent").is_none());
        assert_eq!(r["content"][0]["text"], "diff");
    }

    #[test]
    fn failed_design_is_not_an_error_and_says_so() {
        let r = call_result_json(
            Effect::RunsTools,
            ToolResult::ok("[FAILED] lint").with_data(json!({"ok": false})),
        );
        assert_eq!(r["isError"], false);
        assert!(
            r["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("isError=false")
        );
        let e = call_result_json(Effect::RunsTools, ToolResult::error("no tool"));
        assert_eq!(e["isError"], true);
        assert_eq!(e["content"][0]["text"], "no tool");
    }
}
