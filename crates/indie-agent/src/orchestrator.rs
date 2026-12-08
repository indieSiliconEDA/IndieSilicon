//! Ties a [`Provider`] to a [`ToolHost`] and runs the agentic loop: send the conversation,
//! stream text back to the caller, and when the model asks for tools, run them **only**
//! through [`indie_toolhost::call_allowlisted`]. That is the one place where a name coming back
//! from the model turns into code running, so the allowlist check is load-bearing (ADR-005).
//!
//! The orchestrator never applies edits. A `propose_edit` result carries a `ProposedEdit` in
//! its `data`; the client shows the diff and applies it after a human says yes.

use std::sync::Arc;
use std::time::Duration;

use indie_toolhost::{CancelToken, ToolHost, ToolResult, call_allowlisted};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::config::{DEFAULT_MAX_ITERATIONS, DEFAULT_MAX_OUTPUT_TOKENS};
use crate::message::{ContentBlock, Message};
use crate::prompt::SYSTEM_PROMPT;
use crate::provider::{
    Provider, ProviderError, ProviderRequest, ProviderStreamEvent, StopReason, Usage,
};

/// Hard cap on one tool result sent to the model. Hosts already truncate (~20 KB); this is the
/// backstop.
const MAX_TOOL_OUTPUT_CHARS: usize = 40_000;
const CANCEL_POLL: Duration = Duration::from_millis(50);

/// Tools that run a testbench: only their verdict shows that a design works.
const SIMULATION_TOOLS: [&str; 2] = ["simulate", "run_tests"];

/// Sent once when the model ends a turn after proposing a file change without simulating since.
/// The tag keeps it out of the chat the person sees (`itemsFromMessages` skips it).
pub const VERIFY_CHECK: &str = "<indie_check>Before you finish: you proposed a file change in \
this turn and have not run the simulation since, and lint or synthesis passing does not show that \
the design or testbench works. Read the changed file to see whether it was applied. If it was, run \
`simulate` now and report its verdict, quoting any FAIL line. If it was not applied yet, say that \
the change is not tested. Do not say it passes otherwise.</indie_check>";

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentEvent {
    TextDelta {
        text: String,
    },
    ToolCallStarted {
        id: String,
        name: String,
        input: Value,
    },
    ToolCallResult {
        id: String,
        name: String,
        output: String,
        is_error: bool,
        /// The tool's structured payload (run records, proposed edits, ...).
        #[serde(skip_serializing_if = "Option::is_none")]
        data: Option<Value>,
    },
    Usage {
        usage: Usage,
    },
    /// Something the person should know that doesn't end the turn (truncated or refused reply).
    Notice {
        message: String,
    },
    TurnComplete,
    Cancelled,
    Error {
        message: String,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum OrchestratorError {
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error("internal error: {0}")]
    Internal(String),
    #[error("exceeded {0} model calls in one question; stopping")]
    MaxIterationsExceeded(u32),
    #[error("cancelled")]
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct OrchestratorConfig {
    pub max_iterations: u32,
    pub max_output_tokens: u32,
    pub system_prompt: String,
}

impl Default for OrchestratorConfig {
    fn default() -> Self {
        Self {
            max_iterations: DEFAULT_MAX_ITERATIONS,
            max_output_tokens: DEFAULT_MAX_OUTPUT_TOKENS,
            system_prompt: SYSTEM_PROMPT.to_string(),
        }
    }
}

pub struct Orchestrator {
    provider: Arc<dyn Provider>,
    host: Arc<dyn ToolHost>,
    config: OrchestratorConfig,
}

/// What one model call produced, in block order.
struct ModelTurn {
    blocks: Vec<ContentBlock>,
    /// `(id, name, input or a parse error)` for each tool_use block.
    tool_uses: Vec<(String, String, Result<Value, String>)>,
    stop: Option<StopReason>,
}

impl Orchestrator {
    pub fn new(provider: Arc<dyn Provider>, host: Arc<dyn ToolHost>) -> Self {
        Self::with_config(provider, host, OrchestratorConfig::default())
    }

    pub fn with_config(
        provider: Arc<dyn Provider>,
        host: Arc<dyn ToolHost>,
        config: OrchestratorConfig,
    ) -> Self {
        Self {
            provider,
            host,
            config,
        }
    }

    /// The request the first model call of `user_message` would send. Used by `--dry-run`.
    pub fn first_request(&self, user_message: &str, context: Option<&str>) -> ProviderRequest {
        ProviderRequest {
            system_prompt: self.config.system_prompt.clone(),
            messages: vec![user_turn(user_message, context)],
            tools: self.host.specs(),
            max_tokens: self.config.max_output_tokens,
        }
    }

    /// Runs one user turn to completion, including any number of tool round trips, appending
    /// to `history` and streaming [`AgentEvent`]s to `events`.
    ///
    /// On any error (including cancellation and the iteration cap) `history` is restored to
    /// what it was before the call, so it never ends in a dangling `tool_use`.
    pub async fn run_turn(
        &self,
        history: &mut Vec<Message>,
        user_message: String,
        context: Option<String>,
        cancel: CancelToken,
        events: mpsc::UnboundedSender<AgentEvent>,
    ) -> Result<(), OrchestratorError> {
        let start_len = history.len();
        let result = self
            .run_loop(history, &user_message, context.as_deref(), &cancel, &events)
            .await;
        match &result {
            Ok(()) => {
                let _ = events.send(AgentEvent::TurnComplete);
            }
            Err(e) => {
                history.truncate(start_len);
                let _ = events.send(match e {
                    OrchestratorError::Cancelled => AgentEvent::Cancelled,
                    other => AgentEvent::Error {
                        message: other.to_string(),
                    },
                });
            }
        }
        result
    }

    async fn run_loop(
        &self,
        history: &mut Vec<Message>,
        user_message: &str,
        context: Option<&str>,
        cancel: &CancelToken,
        events: &mpsc::UnboundedSender<AgentEvent>,
    ) -> Result<(), OrchestratorError> {
        history.push(user_turn(user_message, context));
        // A proposed file change not simulated since: the model may not call it working.
        let can_simulate = self
            .host
            .specs()
            .iter()
            .any(|s| SIMULATION_TOOLS.contains(&s.name.as_str()));
        let (mut unverified, mut checked) = (false, false);

        for _ in 0..self.config.max_iterations {
            if cancel.is_cancelled() {
                return Err(OrchestratorError::Cancelled);
            }
            let turn = self.stream_one_turn(history, cancel, events).await?;

            match turn.stop {
                Some(StopReason::ToolUse) if !turn.tool_uses.is_empty() => {}
                stop => {
                    // Nothing to run. Never run tools from a truncated or refused reply, and
                    // never leave a tool_use in history without its tool_result.
                    let notice = match stop {
                        None => {
                            return Err(OrchestratorError::Provider(ProviderError::StreamParse(
                                "the response ended before the model finished".into(),
                            )));
                        }
                        Some(StopReason::MaxTokens) => Some(
                            "the reply was cut off at the output token limit; raise [agent] max_output_tokens",
                        ),
                        Some(StopReason::Refusal) => {
                            Some("the model declined to continue with this request")
                        }
                        _ => None,
                    };
                    if let Some(n) = notice {
                        let _ = events.send(AgentEvent::Notice { message: n.into() });
                    }
                    let blocks: Vec<ContentBlock> = turn
                        .blocks
                        .into_iter()
                        .filter(|b| !matches!(b, ContentBlock::ToolUse { .. }))
                        .collect();
                    if unverified && can_simulate && !checked && stop == Some(StopReason::EndTurn) {
                        checked = true;
                        if !blocks.is_empty() {
                            history.push(Message::assistant(blocks));
                        }
                        let _ = events.send(AgentEvent::Notice {
                            message: "Checking the change with a simulation before the answer"
                                .into(),
                        });
                        history.push(Message::user_text(VERIFY_CHECK));
                        continue;
                    }
                    if !blocks.is_empty() {
                        history.push(Message::assistant(blocks));
                    }
                    return Ok(());
                }
            }

            for (_, name, _) in &turn.tool_uses {
                if name == "propose_edit" {
                    unverified = true;
                } else if SIMULATION_TOOLS.contains(&name.as_str()) {
                    unverified = false;
                }
            }
            history.push(Message::assistant(turn.blocks));
            let results = self
                .execute_tool_calls(turn.tool_uses, cancel, events)
                .await;
            history.push(Message::user_tool_results(results));
            if cancel.is_cancelled() {
                return Err(OrchestratorError::Cancelled);
            }
        }
        Err(OrchestratorError::MaxIterationsExceeded(
            self.config.max_iterations,
        ))
    }

    async fn stream_one_turn(
        &self,
        history: &[Message],
        cancel: &CancelToken,
        events: &mpsc::UnboundedSender<AgentEvent>,
    ) -> Result<ModelTurn, OrchestratorError> {
        let request = ProviderRequest {
            system_prompt: self.config.system_prompt.clone(),
            messages: history.to_vec(),
            tools: self.host.specs(),
            max_tokens: self.config.max_output_tokens,
        };

        let (tx, mut rx) = mpsc::unbounded_channel();
        let provider = self.provider.clone();
        let stream_task = tokio::spawn(async move { provider.stream_message(request, tx).await });

        let mut blocks: Vec<ContentBlock> = Vec::new();
        let mut current_tool: Option<(String, String, String)> = None;
        let mut tool_uses = Vec::new();
        let mut stop = None;
        let mut poll = tokio::time::interval(CANCEL_POLL);

        loop {
            tokio::select! {
                evt = rx.recv() => {
                    let Some(evt) = evt else { break };
                    match evt {
                        ProviderStreamEvent::TextDelta(delta) => {
                            let _ = events.send(AgentEvent::TextDelta { text: delta.clone() });
                            match blocks.last_mut() {
                                Some(ContentBlock::Text { text }) => text.push_str(&delta),
                                _ => blocks.push(ContentBlock::Text { text: delta }),
                            }
                        }
                        ProviderStreamEvent::Thinking { thinking, signature } => {
                            blocks.push(ContentBlock::Thinking { thinking, signature });
                        }
                        ProviderStreamEvent::RedactedThinking { data } => {
                            blocks.push(ContentBlock::RedactedThinking { data });
                        }
                        ProviderStreamEvent::ToolUseStart { id, name } => {
                            current_tool = Some((id, name, String::new()));
                        }
                        ProviderStreamEvent::ToolUseInputDelta { partial_json } => {
                            if let Some((_, _, acc)) = current_tool.as_mut() {
                                acc.push_str(&partial_json);
                            }
                        }
                        ProviderStreamEvent::ToolUseEnd => {
                            if let Some((id, name, acc)) = current_tool.take() {
                                let input = if acc.trim().is_empty() {
                                    Ok(json!({}))
                                } else {
                                    serde_json::from_str::<Value>(&acc)
                                        .map_err(|e| format!("tool input was not valid JSON: {e}"))
                                };
                                // The history keeps whatever the model sent; an unparseable
                                // input is replayed as an empty object.
                                blocks.push(ContentBlock::ToolUse {
                                    id: id.clone(),
                                    name: name.clone(),
                                    input: input.clone().unwrap_or_else(|_| json!({})),
                                });
                                tool_uses.push((id, name, input));
                            }
                        }
                        ProviderStreamEvent::Usage(usage) => {
                            let _ = events.send(AgentEvent::Usage { usage });
                        }
                        ProviderStreamEvent::Stop(reason) => stop = Some(reason),
                    }
                }
                _ = poll.tick() => {
                    if cancel.is_cancelled() {
                        stream_task.abort();
                        return Err(OrchestratorError::Cancelled);
                    }
                }
            }
        }

        match stream_task.await {
            Ok(Ok(())) => Ok(ModelTurn {
                blocks,
                tool_uses,
                stop,
            }),
            Ok(Err(e)) => Err(OrchestratorError::Provider(e)),
            Err(join) => Err(OrchestratorError::Internal(join.to_string())),
        }
    }

    /// Runs each requested tool through the allowlist. Always returns exactly one
    /// `tool_result` per `tool_use`, in order.
    async fn execute_tool_calls(
        &self,
        tool_uses: Vec<(String, String, Result<Value, String>)>,
        cancel: &CancelToken,
        events: &mpsc::UnboundedSender<AgentEvent>,
    ) -> Vec<ContentBlock> {
        let mut results = Vec::with_capacity(tool_uses.len());
        for (id, name, input) in tool_uses {
            let _ = events.send(AgentEvent::ToolCallStarted {
                id: id.clone(),
                name: name.clone(),
                input: input.clone().unwrap_or(Value::Null),
            });

            let result = if cancel.is_cancelled() {
                ToolResult::error("cancelled before the tool ran")
            } else {
                match input {
                    Err(msg) => ToolResult::error(msg),
                    Ok(input) => {
                        let host = self.host.clone();
                        let cancel = cancel.clone();
                        let tool = name.clone();
                        tokio::task::spawn_blocking(move || {
                            call_allowlisted(&*host, &tool, &input, &cancel)
                        })
                        .await
                        .unwrap_or_else(|e| ToolResult::error(format!("tool panicked: {e}")))
                    }
                }
            };

            let output = truncate_output(&result.content);
            let _ = events.send(AgentEvent::ToolCallResult {
                id: id.clone(),
                name,
                output: output.clone(),
                is_error: result.is_error,
                data: result.data,
            });
            results.push(ContentBlock::ToolResult {
                tool_use_id: id,
                content: output,
                is_error: Some(result.is_error),
            });
        }
        results
    }
}

/// Builds the user message: optional project context first, then the question.
fn user_turn(question: &str, context: Option<&str>) -> Message {
    let mut content = Vec::new();
    if let Some(c) = context.filter(|c| !c.trim().is_empty()) {
        content.push(ContentBlock::Text {
            text: c.to_string(),
        });
    }
    content.push(ContentBlock::Text {
        text: question.to_string(),
    });
    Message::user(content)
}

fn truncate_output(s: &str) -> String {
    if s.chars().count() <= MAX_TOOL_OUTPUT_CHARS {
        return s.to_string();
    }
    let head: String = s.chars().take(MAX_TOOL_OUTPUT_CHARS).collect();
    format!("{head}\n[truncated: output exceeded {MAX_TOOL_OUTPUT_CHARS} characters]")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::Role;
    use crate::testing::{ScriptedProvider, Step};
    use indie_toolhost::fake::FakeHost;

    fn collect(rx: &mut mpsc::UnboundedReceiver<AgentEvent>) -> Vec<AgentEvent> {
        let mut v = Vec::new();
        while let Ok(e) = rx.try_recv() {
            v.push(e);
        }
        v
    }

    async fn run(
        provider: Arc<ScriptedProvider>,
        host: Arc<FakeHost>,
        config: OrchestratorConfig,
        history: &mut Vec<Message>,
    ) -> (Result<(), OrchestratorError>, Vec<AgentEvent>) {
        let o = Orchestrator::with_config(provider, host, config);
        let (tx, mut rx) = mpsc::unbounded_channel();
        let r = o
            .run_turn(history, "hello".into(), None, CancelToken::new(), tx)
            .await;
        (r, collect(&mut rx))
    }

    #[tokio::test]
    async fn two_step_tool_loop_runs_the_tool_and_finishes() {
        let provider = Arc::new(ScriptedProvider::new(vec![
            Step::tool_use("call_1", "echo", r#"{"text":"hi"}"#, Some("checking")),
            Step::text("done"),
        ]));
        let host = Arc::new(FakeHost::default());
        let mut history = Vec::new();
        let (r, events) = run(
            provider.clone(),
            host.clone(),
            Default::default(),
            &mut history,
        )
        .await;
        r.unwrap();

        assert_eq!(host.calls(), 1);
        assert!(events.iter().any(|e| matches!(e,
            AgentEvent::ToolCallResult { output, is_error: false, .. } if output == "hi")));
        assert!(matches!(events.last(), Some(AgentEvent::TurnComplete)));
        // user, assistant(text + tool_use), user(tool_result), assistant(text)
        assert_eq!(history.len(), 4);
        assert!(matches!(
            history[2].content[0],
            ContentBlock::ToolResult { .. }
        ));
        // The second model call saw the tool result.
        let reqs = provider.requests();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[1].messages.len(), 3);
        assert_eq!(reqs[1].messages[2].role, Role::User);
    }

    #[tokio::test]
    async fn unknown_tool_is_refused_before_the_host_runs() {
        let provider = Arc::new(ScriptedProvider::new(vec![
            Step::tool_use("c1", "rm_rf_everything", "{}", None),
            Step::text("ok"),
        ]));
        let host = Arc::new(FakeHost::default());
        let mut history = Vec::new();
        let (r, events) = run(provider, host.clone(), Default::default(), &mut history).await;
        r.unwrap();
        assert_eq!(host.calls(), 0, "the host must never see an unlisted tool");
        let refusal = events
            .iter()
            .find_map(|e| match e {
                AgentEvent::ToolCallResult {
                    output, is_error, ..
                } => Some((output.clone(), *is_error)),
                _ => None,
            })
            .unwrap();
        assert!(refusal.1);
        assert!(refusal.0.contains("refused"));
    }

    #[tokio::test]
    async fn iteration_cap_is_enforced_and_history_is_restored() {
        let steps: Vec<Step> = (0..10)
            .map(|i| Step::tool_use(&format!("c{i}"), "echo", r#"{"text":"x"}"#, None))
            .collect();
        let provider = Arc::new(ScriptedProvider::new(steps));
        let host = Arc::new(FakeHost::default());
        let mut history = vec![Message::user_text("earlier")];
        let config = OrchestratorConfig {
            max_iterations: 3,
            ..Default::default()
        };
        let (r, events) = run(provider.clone(), host.clone(), config, &mut history).await;
        assert!(matches!(
            r,
            Err(OrchestratorError::MaxIterationsExceeded(3))
        ));
        assert_eq!(provider.requests().len(), 3);
        assert_eq!(host.calls(), 3);
        assert!(matches!(events.last(), Some(AgentEvent::Error { .. })));
        assert_eq!(history.len(), 1, "failed turns leave no trace");
    }

    #[tokio::test]
    async fn invalid_tool_json_is_an_error_result_and_the_tool_does_not_run() {
        let provider = Arc::new(ScriptedProvider::new(vec![
            Step::tool_use("c1", "echo", r#"{"text": "#, None),
            Step::text("sorry"),
        ]));
        let host = Arc::new(FakeHost::default());
        let mut history = Vec::new();
        let (r, events) = run(provider, host.clone(), Default::default(), &mut history).await;
        r.unwrap();
        assert_eq!(host.calls(), 0);
        assert!(events.iter().any(|e| matches!(e,
            AgentEvent::ToolCallResult { output, is_error: true, .. } if output.contains("not valid JSON"))));
    }

    #[tokio::test]
    async fn thinking_blocks_are_kept_in_order_and_replayed() {
        let provider = Arc::new(ScriptedProvider::new(vec![
            Step::thinking_then_tool("c1", "echo", r#"{"text":"t"}"#),
            Step::text("fin"),
        ]));
        let host = Arc::new(FakeHost::default());
        let mut history = Vec::new();
        let (r, _) = run(provider.clone(), host, Default::default(), &mut history).await;
        r.unwrap();
        assert!(matches!(
            history[1].content[0],
            ContentBlock::Thinking { ref signature, .. } if signature == "sig-1"
        ));
        let second = &provider.requests()[1];
        assert!(matches!(
            second.messages[1].content[0],
            ContentBlock::Thinking { .. }
        ));
    }

    #[tokio::test]
    async fn truncated_reply_never_runs_tools_or_leaves_dangling_tool_use() {
        let provider = Arc::new(ScriptedProvider::new(vec![Step::tool_use_with_stop(
            "c1",
            "echo",
            r#"{"text":"x"}"#,
            StopReason::MaxTokens,
        )]));
        let host = Arc::new(FakeHost::default());
        let mut history = Vec::new();
        let (r, events) = run(provider, host.clone(), Default::default(), &mut history).await;
        r.unwrap();
        assert_eq!(host.calls(), 0);
        assert!(
            events
                .iter()
                .any(|e| matches!(e, AgentEvent::Notice { .. }))
        );
        assert!(
            history
                .iter()
                .flat_map(|m| &m.content)
                .all(|b| !matches!(b, ContentBlock::ToolUse { .. }))
        );
    }

    #[tokio::test]
    async fn provider_error_surfaces_and_restores_history() {
        let provider = Arc::new(ScriptedProvider::new(vec![Step::error("boom")]));
        let host = Arc::new(FakeHost::default());
        let mut history = Vec::new();
        let (r, events) = run(provider, host, Default::default(), &mut history).await;
        assert!(matches!(r, Err(OrchestratorError::Provider(_))));
        assert!(history.is_empty());
        assert!(
            matches!(events.last(), Some(AgentEvent::Error { message }) if message.contains("boom"))
        );
    }

    #[tokio::test]
    async fn cancelling_while_the_model_streams_stops_the_turn() {
        let provider = Arc::new(ScriptedProvider::new(vec![Step::hang()]));
        let host = Arc::new(FakeHost::default());
        let o = Orchestrator::new(provider, host);
        let (tx, mut rx) = mpsc::unbounded_channel();
        let cancel = CancelToken::new();
        let c2 = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            c2.cancel();
        });
        let mut history = Vec::new();
        let r = o.run_turn(&mut history, "q".into(), None, cancel, tx).await;
        assert!(matches!(r, Err(OrchestratorError::Cancelled)));
        assert!(history.is_empty());
        assert!(matches!(
            collect(&mut rx).last(),
            Some(AgentEvent::Cancelled)
        ));
    }

    #[tokio::test]
    async fn the_token_reaches_the_tool_and_cancels_after_it_returns() {
        let provider = Arc::new(ScriptedProvider::new(vec![
            Step::tool_use("c1", "echo", r#"{"text":"x"}"#, None),
            Step::text("never"),
        ]));
        let host = Arc::new(FakeHost::default());
        let o = Orchestrator::new(provider.clone(), host);
        let (tx, _rx) = mpsc::unbounded_channel();
        let cancel = CancelToken::new();
        cancel.cancel();
        let mut history = Vec::new();
        let r = o.run_turn(&mut history, "q".into(), None, cancel, tx).await;
        assert!(matches!(r, Err(OrchestratorError::Cancelled)));
        assert!(provider.requests().is_empty(), "no model call after cancel");
    }

    #[test]
    fn context_goes_in_the_user_message_not_the_system_prompt() {
        let o = Orchestrator::new(
            Arc::new(ScriptedProvider::new(vec![])),
            Arc::new(FakeHost::default()),
        );
        let req = o.first_request("why?", Some("<project_context>x</project_context>"));
        assert!(!req.system_prompt.contains("project_context>x"));
        assert_eq!(req.messages[0].content.len(), 2);
        assert_eq!(req.tools.len(), 2);
    }

    #[test]
    fn events_serialize_as_tagged_ndjson_lines() {
        let line = serde_json::to_string(&AgentEvent::ToolCallResult {
            id: "c1".into(),
            name: "lint".into(),
            output: "ok".into(),
            is_error: false,
            data: None,
        })
        .unwrap();
        assert_eq!(
            line,
            r#"{"type":"tool_call_result","id":"c1","name":"lint","output":"ok","is_error":false}"#
        );
        assert_eq!(
            serde_json::to_string(&AgentEvent::TurnComplete).unwrap(),
            r#"{"type":"turn_complete"}"#
        );
    }

    #[test]
    fn long_tool_output_is_truncated_with_a_marker() {
        let long = "x".repeat(MAX_TOOL_OUTPUT_CHARS + 10);
        let t = truncate_output(&long);
        assert!(t.contains("[truncated"));
        assert!(t.len() < long.len() + 100);
        assert_eq!(truncate_output("short"), "short");
    }
}

#[cfg(test)]
mod edit_tests {
    use super::*;
    use crate::testing::{ScriptedProvider, Step};
    use indie_toolhost::{Effect, ToolSpec, edit::make_edit};

    /// A host with a `propose_edit` tool that builds a real `ProposedEdit` over a temp dir.
    struct ProposeHost(std::path::PathBuf);

    impl ToolHost for ProposeHost {
        fn specs(&self) -> Vec<ToolSpec> {
            vec![ToolSpec {
                name: "propose_edit".into(),
                description: "propose".into(),
                input_schema: json!({"type": "object"}),
                effect: Effect::ProposesChanges,
            }]
        }
        fn call(&self, _name: &str, input: &Value, _c: &CancelToken) -> ToolResult {
            let new = input["new_content"].as_str().unwrap_or("");
            match make_edit(&self.0, "rtl/a.v", new, "fix") {
                Ok(e) => ToolResult::ok(e.unified_diff.clone())
                    .with_data(serde_json::to_value(e).unwrap()),
                Err(e) => ToolResult::error(e.to_string()),
            }
        }
    }

    #[tokio::test]
    async fn a_proposed_edit_is_returned_as_data_and_never_applied_by_the_loop() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("rtl")).unwrap();
        let file = dir.path().join("rtl/a.v");
        std::fs::write(&file, "count + 2\n").unwrap();

        let provider = Arc::new(ScriptedProvider::new(vec![
            Step::tool_use(
                "c1",
                "propose_edit",
                r#"{"new_content":"count + 1\n"}"#,
                None,
            ),
            Step::text("I proposed a fix."),
        ]));
        let o = Orchestrator::new(provider, Arc::new(ProposeHost(dir.path().to_path_buf())));
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut history = Vec::new();
        o.run_turn(&mut history, "fix it".into(), None, CancelToken::new(), tx)
            .await
            .unwrap();

        assert_eq!(std::fs::read_to_string(&file).unwrap(), "count + 2\n");
        let mut found = None;
        while let Ok(e) = rx.try_recv() {
            if let AgentEvent::ToolCallResult { data: Some(d), .. } = e {
                found = Some(d);
            }
        }
        let edits = crate::edits::extract_proposed_edits(&found.unwrap());
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].new_content, "count + 1\n");
    }

    /// `propose_edit` and `simulate`: the chat's tools for changing and checking a design.
    struct EditAndSimHost(std::path::PathBuf);

    impl ToolHost for EditAndSimHost {
        fn specs(&self) -> Vec<ToolSpec> {
            let mut s = ProposeHost(self.0.clone()).specs();
            s.push(ToolSpec {
                name: "simulate".into(),
                description: "simulate".into(),
                input_schema: json!({"type": "object"}),
                effect: Effect::RunsTools,
            });
            s
        }
        fn call(&self, name: &str, input: &Value, c: &CancelToken) -> ToolResult {
            match name {
                "simulate" => ToolResult::ok("FAIL: async reset did not initialize"),
                _ => ProposeHost(self.0.clone()).call(name, input, c),
            }
        }
    }

    async fn run(steps: Vec<Step>) -> (Vec<ProviderRequest>, Vec<Message>, Vec<AgentEvent>) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("rtl")).unwrap();
        std::fs::write(dir.path().join("rtl/a.v"), "count + 2\n").unwrap();
        let provider = Arc::new(ScriptedProvider::new(steps));
        let o = Orchestrator::new(
            provider.clone(),
            Arc::new(EditAndSimHost(dir.path().to_path_buf())),
        );
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut history = Vec::new();
        o.run_turn(
            &mut history,
            "fix the testbench".into(),
            None,
            CancelToken::new(),
            tx,
        )
        .await
        .unwrap();
        let mut events = Vec::new();
        while let Ok(e) = rx.try_recv() {
            events.push(e);
        }
        (provider.requests(), history, events)
    }

    #[tokio::test]
    async fn a_change_not_simulated_since_is_sent_back_once_before_the_answer() {
        let edit = || {
            Step::tool_use(
                "c1",
                "propose_edit",
                r#"{"new_content":"count + 1\n"}"#,
                None,
            )
        };
        let (requests, history, events) = run(vec![
            edit(),
            Step::text("All checks pass."),
            Step::tool_use("c2", "simulate", "{}", None),
            Step::text("The simulation fails: FAIL: async reset did not initialize."),
        ])
        .await;
        assert_eq!(
            requests.len(),
            4,
            "the model was asked once more, then simulated"
        );
        let check = history.iter().any(|m| {
            m.content.iter().any(
                |b| matches!(b, ContentBlock::Text { text } if text.starts_with("<indie_check>")),
            )
        });
        assert!(
            check,
            "the check is in the history, tagged so the chat view hides it"
        );
        assert!(events.iter().any(
            |e| matches!(e, AgentEvent::Notice { message } if message.contains("simulation"))
        ));
    }

    #[tokio::test]
    async fn a_change_that_was_simulated_after_is_answered_without_a_check() {
        let (requests, ..) = run(vec![
            Step::tool_use(
                "c1",
                "propose_edit",
                r#"{"new_content":"count + 1\n"}"#,
                None,
            ),
            Step::tool_use("c2", "simulate", "{}", None),
            Step::text("The simulation fails."),
        ])
        .await;
        assert_eq!(requests.len(), 3);
        // A question with no change needs no simulation either.
        let (requests, ..) = run(vec![Step::text("It is a 5-bit LFSR.")]).await;
        assert_eq!(requests.len(), 1);
    }

    #[tokio::test]
    async fn the_check_is_asked_only_once() {
        let (requests, ..) = run(vec![
            Step::tool_use(
                "c1",
                "propose_edit",
                r#"{"new_content":"count + 1\n"}"#,
                None,
            ),
            Step::text("Done."),
            Step::text("It is not applied yet, so it is not tested."),
        ])
        .await;
        assert_eq!(requests.len(), 3);
    }
}
