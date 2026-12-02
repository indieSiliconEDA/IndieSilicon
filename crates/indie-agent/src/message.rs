//! Conversation types, shaped to serialize directly into the Anthropic Messages API
//! request format. Provider-agnostic in name so another provider can map onto them.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Message {
    pub role: Role,
    pub content: Vec<ContentBlock>,
}

impl Message {
    pub fn user_text(text: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: vec![ContentBlock::Text { text: text.into() }],
        }
    }

    pub fn user(content: Vec<ContentBlock>) -> Self {
        Self {
            role: Role::User,
            content,
        }
    }

    pub fn assistant(content: Vec<ContentBlock>) -> Self {
        Self {
            role: Role::Assistant,
            content,
        }
    }

    pub fn user_tool_results(results: Vec<ContentBlock>) -> Self {
        Self::user(results)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    Text {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        tool_use_id: String,
        content: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        is_error: Option<bool>,
    },
    /// Model reasoning. Must be sent back to the API unchanged in later requests of the
    /// same conversation (the signature binds it to the conversation that produced it).
    Thinking {
        thinking: String,
        signature: String,
    },
    /// Reasoning the API withheld; opaque, and likewise returned unchanged.
    RedactedThinking {
        data: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn blocks_serialize_to_the_api_shape() {
        let v = serde_json::to_value(Message::assistant(vec![
            ContentBlock::Thinking {
                thinking: String::new(),
                signature: "sig".into(),
            },
            ContentBlock::ToolUse {
                id: "t1".into(),
                name: "lint".into(),
                input: json!({}),
            },
        ]))
        .unwrap();
        assert_eq!(
            v,
            json!({"role": "assistant", "content": [
                {"type": "thinking", "thinking": "", "signature": "sig"},
                {"type": "tool_use", "id": "t1", "name": "lint", "input": {}}
            ]})
        );
        let r = serde_json::to_value(ContentBlock::ToolResult {
            tool_use_id: "t1".into(),
            content: "ok".into(),
            is_error: None,
        })
        .unwrap();
        assert_eq!(
            r,
            json!({"type": "tool_result", "tool_use_id": "t1", "content": "ok"})
        );
    }
}
