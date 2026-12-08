//! The model side of autopilot (ADR-018): [`ProviderAuthor`] implements the engine's `Author`
//! port over any [`Provider`] (Claude or a local model) with the existing [`Orchestrator`].
//!
//! The author gets a filtered tool host: it can read the project and call `propose_edit`, and
//! nothing else. It cannot run lint, simulation or the flow, so it cannot choose pipeline steps
//! (the engine does), and it has no shell (hard rule 4). Files it proposes come back as
//! proposals; the engine rebuilds and shows them, and a person approves.
//!
//! The repair prompt already carries the failing step's diagnostics, the end of its log and the
//! current files (the same data `failure_context` would pack), so no second context block is added:
//! on a small context window the duplicate would only crowd out the files.

use std::sync::Arc;
use std::time::{Duration, Instant};

use indie_core::autopilot::{Author, AuthorError, ModelActivity, ModelReply, ModelTask};
use indie_core::toolhost::IndieToolHost;
use indie_core::{CancelToken, Workspace};
use indie_toolhost::{ToolHost, ToolResult, ToolSpec};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::edits::{extract_proposed_edits, latest_per_path};
use crate::{AgentEvent, Orchestrator, OrchestratorConfig, OrchestratorError, Provider};

/// The only tools the autopilot model sees: read the project, propose a file. `run_*`, `lint`,
/// `simulate` and `synthesize` are the engine's job.
pub const AUTHOR_TOOLS: [&str; 6] = [
    "project_info",
    "list_files",
    "read_file",
    "search",
    "read_run",
    "propose_edit",
];

/// Cap on model calls inside one round (a write round needs about three: two files, a closing line).
const MAX_ITERATIONS: u32 = 24; // one propose_edit per file of a multi-module design, plus a few reads

/// Live text is sent in pieces of about this many characters (or after `TEXT_FLUSH`), not per token.
const TEXT_CHUNK: usize = 200;
const TEXT_FLUSH: Duration = Duration::from_millis(300);
/// A tool result shown live is clipped to this many characters (a file read back can be long).
const LIVE_RESULT_CHARS: usize = 4000;

/// A [`ToolHost`] that exposes only the tools in `allowed`.
pub struct RestrictedHost<H> {
    inner: H,
    allowed: &'static [&'static str],
}

impl<H: ToolHost> RestrictedHost<H> {
    pub fn new(inner: H, allowed: &'static [&'static str]) -> Self {
        Self { inner, allowed }
    }
}

impl<H: ToolHost> ToolHost for RestrictedHost<H> {
    fn specs(&self) -> Vec<ToolSpec> {
        self.inner
            .specs()
            .into_iter()
            .filter(|s| self.allowed.contains(&s.name.as_str()))
            .collect()
    }

    fn call(&self, name: &str, input: &Value, cancel: &CancelToken) -> ToolResult {
        // `call_allowlisted` has checked already; this keeps the host safe on its own.
        if !self.allowed.contains(&name) {
            return ToolResult::error(format!("refused: '{name}' is not available here"));
        }
        self.inner.call(name, input, cancel)
    }
}

pub struct ProviderAuthor {
    provider: Arc<dyn Provider>,
    max_output_tokens: u32,
}

impl ProviderAuthor {
    pub fn new(provider: Arc<dyn Provider>, max_output_tokens: u32) -> Self {
        Self {
            provider,
            max_output_tokens,
        }
    }
}

impl Author for ProviderAuthor {
    fn author(
        &mut self,
        task: &ModelTask,
        cancel: &CancelToken,
        live: &mut dyn FnMut(ModelActivity),
    ) -> Result<ModelReply, AuthorError> {
        // A fresh workspace per call: the project may have changed since the last one
        // (approved files, a new `[sim]` section).
        let ws = Arc::new(
            Workspace::open(&task.root).map_err(|e| AuthorError::Failed(format!("{e:#}")))?,
        );
        let host: Arc<dyn ToolHost> = Arc::new(RestrictedHost::new(
            IndieToolHost::shared(ws),
            &AUTHOR_TOOLS,
        ));
        let orch = Orchestrator::with_config(
            self.provider.clone(),
            host,
            OrchestratorConfig {
                max_iterations: MAX_ITERATIONS,
                max_output_tokens: self.max_output_tokens,
                system_prompt: task.system.clone(),
            },
        );
        // A runtime per call: dropping it ends any request the orchestrator left behind.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| AuthorError::Failed(e.to_string()))?;
        let (result, timed_out) = rt.block_on(turn(&orch, task, cancel, live));
        match result {
            Ok(reply) => Ok(reply),
            Err(OrchestratorError::Cancelled) if timed_out => Err(AuthorError::TimedOut),
            Err(OrchestratorError::Cancelled) => Err(AuthorError::Cancelled),
            Err(e) => Err(AuthorError::Failed(e.to_string())),
        }
    }
}

/// One model turn with a deadline. Cancel (the caller's or the deadline) goes through a token the
/// orchestrator polls, which also stops a running tool.
async fn turn(
    orch: &Orchestrator,
    task: &ModelTask,
    cancel: &CancelToken,
    live: &mut dyn FnMut(ModelActivity),
) -> (Result<ModelReply, OrchestratorError>, bool) {
    let run = CancelToken::new();
    let timed_out = std::cell::Cell::new(false);
    let start = Instant::now();
    let deadline: Duration = task.deadline;
    let watcher = async {
        loop {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if cancel.is_cancelled() {
                break;
            }
            if start.elapsed() >= deadline {
                timed_out.set(true);
                break;
            }
        }
        run.cancel();
        std::future::pending::<()>().await;
    };

    let (tx, mut rx) = mpsc::unbounded_channel();
    let drive = async {
        let mut history = Vec::new();
        orch.run_turn(&mut history, task.prompt.clone(), None, run.clone(), tx)
            .await
    };
    let collect = async {
        let mut reply = ModelReply::default();
        let mut edits = Vec::new();
        let mut called: Vec<String> = Vec::new();
        let mut text_chars = 0usize;
        let mut text = String::new();
        let mut flushed = Instant::now();
        fn flush(text: &mut String, live: &mut dyn FnMut(ModelActivity)) {
            if !text.is_empty() {
                live(ModelActivity::Text {
                    text: std::mem::take(text),
                });
            }
        }
        while let Some(ev) = rx.recv().await {
            if !matches!(ev, AgentEvent::TextDelta { .. }) {
                flush(&mut text, live);
            }
            match ev {
                AgentEvent::ToolCallStarted { id, name, input } => {
                    called.push(name.clone());
                    live(ModelActivity::ToolCall { id, name, input });
                }
                AgentEvent::TextDelta { text: t } => {
                    text_chars += t.chars().count();
                    text.push_str(&t);
                    if text.len() >= TEXT_CHUNK || flushed.elapsed() >= TEXT_FLUSH {
                        flush(&mut text, live);
                        flushed = Instant::now();
                    }
                }
                AgentEvent::ToolCallResult {
                    id,
                    name,
                    output,
                    is_error,
                    data,
                } => {
                    let output = match output.char_indices().nth(LIVE_RESULT_CHARS) {
                        Some((cut, _)) => format!("{}\n[clipped]", &output[..cut]),
                        None => output,
                    };
                    if let (Some(d), false, "propose_edit") = (&data, is_error, name.as_str()) {
                        edits.extend(extract_proposed_edits(d));
                    }
                    live(ModelActivity::ToolResult {
                        id,
                        name,
                        output,
                        is_error,
                    });
                }
                AgentEvent::Usage { usage } => {
                    reply.input_tokens += usage.input_tokens.unwrap_or(0);
                    reply.output_tokens += usage.output_tokens.unwrap_or(0);
                }
                _ => {}
            }
        }
        flush(&mut text, live);
        reply.edits = latest_per_path(edits);
        reply.note = if called.is_empty() {
            format!("no tool call, {text_chars} characters of text")
        } else {
            format!("tool calls: {}", called.join(", "))
        };
        reply
    };
    let work = async {
        let (res, reply) = tokio::join!(drive, collect);
        res.map(|()| reply)
    };
    let res = tokio::select! {
        r = work => r,
        _ = watcher => unreachable!("the watcher never completes"),
    };
    (res, timed_out.get())
}

#[cfg(test)]
mod tests;
