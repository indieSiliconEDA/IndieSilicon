//! A scripted [`Provider`] so the whole agent loop can be tested offline. Enabled for this
//! crate's own tests and, for other crates' tests, by the `test-util` feature.

use std::collections::VecDeque;
use std::sync::Mutex;

use async_trait::async_trait;
use tokio::sync::mpsc;

use crate::provider::{
    Provider, ProviderError, ProviderRequest, ProviderStreamEvent, StopReason, Usage,
};

/// One scripted model response.
#[derive(Debug, Clone)]
pub struct Step {
    events: Vec<ProviderStreamEvent>,
    error: Option<String>,
    hang: bool,
}

impl Step {
    fn events(events: Vec<ProviderStreamEvent>) -> Self {
        Self {
            events,
            error: None,
            hang: false,
        }
    }

    /// A final text answer.
    pub fn text(text: &str) -> Self {
        Self::events(vec![
            ProviderStreamEvent::TextDelta(text.to_string()),
            ProviderStreamEvent::Stop(StopReason::EndTurn),
        ])
    }

    /// Optional text, then one tool call whose JSON input arrives in two fragments, then
    /// `stop_reason: tool_use`.
    pub fn tool_use(id: &str, name: &str, input_json: &str, preface: Option<&str>) -> Self {
        let mut events = Vec::new();
        if let Some(p) = preface {
            events.push(ProviderStreamEvent::TextDelta(p.to_string()));
        }
        events.extend(tool_events(id, name, input_json));
        events.push(ProviderStreamEvent::Stop(StopReason::ToolUse));
        Self::events(events)
    }

    /// Like [`Self::tool_use`] but ends with an arbitrary stop reason.
    pub fn tool_use_with_stop(id: &str, name: &str, input_json: &str, stop: StopReason) -> Self {
        let mut events = tool_events(id, name, input_json);
        events.push(ProviderStreamEvent::Stop(stop));
        Self::events(events)
    }

    /// A thinking block (signature `sig-1`) followed by a tool call.
    pub fn thinking_then_tool(id: &str, name: &str, input_json: &str) -> Self {
        let mut events = vec![
            ProviderStreamEvent::Usage(Usage {
                input_tokens: Some(10),
                ..Default::default()
            }),
            ProviderStreamEvent::Thinking {
                thinking: String::new(),
                signature: "sig-1".into(),
            },
        ];
        events.extend(tool_events(id, name, input_json));
        events.push(ProviderStreamEvent::Stop(StopReason::ToolUse));
        Self::events(events)
    }

    /// The provider fails with this message.
    pub fn error(message: &str) -> Self {
        Self {
            events: Vec::new(),
            error: Some(message.to_string()),
            hang: false,
        }
    }

    /// The provider never produces anything (to test cancellation).
    pub fn hang() -> Self {
        Self {
            events: Vec::new(),
            error: None,
            hang: true,
        }
    }
}

fn tool_events(id: &str, name: &str, input_json: &str) -> Vec<ProviderStreamEvent> {
    let mid = input_json
        .char_indices()
        .map(|(i, _)| i)
        .nth(input_json.chars().count() / 2)
        .unwrap_or(0);
    vec![
        ProviderStreamEvent::ToolUseStart {
            id: id.to_string(),
            name: name.to_string(),
        },
        ProviderStreamEvent::ToolUseInputDelta {
            partial_json: input_json[..mid].to_string(),
        },
        ProviderStreamEvent::ToolUseInputDelta {
            partial_json: input_json[mid..].to_string(),
        },
        ProviderStreamEvent::ToolUseEnd,
    ]
}

/// Plays its steps back one per model call and records every request it receives.
pub struct ScriptedProvider {
    steps: Mutex<VecDeque<Step>>,
    requests: Mutex<Vec<ProviderRequest>>,
}

impl ScriptedProvider {
    pub fn new(steps: Vec<Step>) -> Self {
        Self {
            steps: Mutex::new(steps.into()),
            requests: Mutex::new(Vec::new()),
        }
    }

    /// Every request received so far.
    pub fn requests(&self) -> Vec<ProviderRequest> {
        self.requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl Provider for ScriptedProvider {
    fn name(&self) -> &'static str {
        "scripted"
    }

    async fn stream_message(
        &self,
        request: ProviderRequest,
        tx: mpsc::UnboundedSender<ProviderStreamEvent>,
    ) -> Result<(), ProviderError> {
        self.requests.lock().unwrap().push(request);
        let step = self.steps.lock().unwrap().pop_front();
        let Some(step) = step else {
            return Err(ProviderError::Api(
                "scripted provider ran out of steps".into(),
            ));
        };
        if step.hang {
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        }
        if let Some(e) = step.error {
            return Err(ProviderError::Api(e));
        }
        for e in step.events {
            let _ = tx.send(e);
        }
        Ok(())
    }
}
