//! Events a running flow streams to its client, and the JSON-lines protocol the Python shim
//! speaks (`shim/README.md`). The shim emits this same schema, so one type serves both.

use std::path::PathBuf;

use anyhow::{Context, Result};
use indie_tools::Diagnostic;
use serde::{Deserialize, Serialize};

use crate::metrics::FlowMetrics;
use crate::step::{StepInfo, StepState};

/// Where a client sends events. `Sync` because flows read process output on a second thread
/// (the same shape as `indie_core::EventSink`).
pub type FlowSink<'a> = &'a (dyn Fn(&FlowEvent) + Sync);

/// One event, serialised as a JSON object with an `event` tag: `{"event":"step_started",...}`.
///
/// Order guaranteed to clients: `FlowStarted` first, then for each step that runs
/// `StepStarted`, any number of `StepLog`/`Diagnostic`/`Artifact`, `StepFinished`; steps that
/// do not run get a `StepFinished` with state `skipped` and no `StepStarted`; `FlowFinished`
/// last. A flow that fails before it starts returns an error instead of events.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum FlowEvent {
    FlowStarted {
        flow: String,
        run_dir: PathBuf,
        /// All steps in order, so the UI can draw the graph before anything runs.
        steps: Vec<StepInfo>,
    },
    StepStarted {
        id: String,
    },
    /// One line of the step's output (stdout and stderr merged), without a newline.
    StepLog {
        id: String,
        line: String,
    },
    StepFinished {
        id: String,
        state: StepState,
        duration_ms: u64,
        #[serde(default)]
        metrics: FlowMetrics,
    },
    /// A problem found while the step ran (unified model, ADR-004). Paths are host paths.
    Diagnostic {
        id: String,
        diagnostic: Diagnostic,
    },
    /// A file the step produced (see [`crate::artifact_kind`]). Host path.
    Artifact {
        id: String,
        kind: String,
        path: PathBuf,
    },
    FlowFinished {
        ok: bool,
        cancelled: bool,
        summary: String,
    },
}

impl FlowEvent {
    /// Parses one line of the shim's stdout. `Ok(None)` for a line that is not a JSON object
    /// (tools print plain text now and then: log it, don't fail). `Err` for a JSON object
    /// with an `event` this version does not know or with the wrong fields, so protocol drift
    /// is loud.
    pub fn parse_line(line: &str) -> Result<Option<FlowEvent>> {
        let t = line.trim();
        if !t.starts_with('{') {
            return Ok(None);
        }
        let ev = serde_json::from_str::<FlowEvent>(t)
            .with_context(|| format!("unrecognised shim event: {}", truncate(t, 200)))?;
        Ok(Some(ev))
    }

    /// The step this event belongs to, if any.
    pub fn step_id(&self) -> Option<&str> {
        match self {
            FlowEvent::StepStarted { id }
            | FlowEvent::StepLog { id, .. }
            | FlowEvent::StepFinished { id, .. }
            | FlowEvent::Diagnostic { id, .. }
            | FlowEvent::Artifact { id, .. } => Some(id),
            FlowEvent::FlowStarted { .. } | FlowEvent::FlowFinished { .. } => None,
        }
    }

    /// One JSON line, the form the CLI prints under `--json` and the shim writes.
    pub fn to_line(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &s[..end])
}

#[cfg(test)]
mod tests {
    use super::*;
    use indie_tools::Severity;
    use serde_json::json;

    #[test]
    fn events_round_trip_as_tagged_json() {
        let ev = FlowEvent::StepFinished {
            id: "OpenROAD.CTS".into(),
            state: StepState::Warn,
            duration_ms: 1500,
            metrics: FlowMetrics {
                wns_ns: Some(-0.1),
                ..Default::default()
            },
        };
        let v: serde_json::Value = serde_json::from_str(&ev.to_line()).unwrap();
        assert_eq!(
            v,
            json!({"event":"step_finished","id":"OpenROAD.CTS","state":"warn",
                   "duration_ms":1500,"metrics":{"wns_ns":-0.1}})
        );
        assert_eq!(FlowEvent::parse_line(&ev.to_line()).unwrap(), Some(ev));
    }

    #[test]
    fn shim_lines_parse_and_plain_text_is_not_an_error() {
        assert_eq!(FlowEvent::parse_line("[INFO] placing...").unwrap(), None);
        assert_eq!(FlowEvent::parse_line("").unwrap(), None);
        let e = FlowEvent::parse_line(r#"{"event":"step_started","id":"Yosys.Synthesis"}"#)
            .unwrap()
            .unwrap();
        assert_eq!(e.step_id(), Some("Yosys.Synthesis"));
        // metrics is optional on the wire
        let e = FlowEvent::parse_line(
            r#"{"event":"step_finished","id":"a","state":"ok","duration_ms":3}"#,
        )
        .unwrap()
        .unwrap();
        assert!(matches!(e, FlowEvent::StepFinished { ref metrics, .. } if metrics.is_empty()));
        let d = FlowEvent::parse_line(
            r#"{"event":"diagnostic","id":"a","diagnostic":{"severity":"warning","tool":"openroad","message":"m"}}"#,
        )
        .unwrap()
        .unwrap();
        assert!(
            matches!(d, FlowEvent::Diagnostic { diagnostic, .. } if diagnostic.severity == Severity::Warning)
        );
    }

    #[test]
    fn unknown_events_and_bad_fields_are_errors() {
        assert!(FlowEvent::parse_line(r#"{"event":"teleport"}"#).is_err());
        assert!(FlowEvent::parse_line(r#"{"event":"step_started"}"#).is_err());
        assert!(FlowEvent::parse_line(r#"{"id":"a"}"#).is_err());
    }
}
