//! The outcome of a flow run, and the collector that builds it from the event stream.

use std::path::PathBuf;

use chrono::{DateTime, Local};
use indie_tools::{Diagnostic, Severity};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::event::FlowEvent;
use crate::metrics::FlowMetrics;
use crate::step::{StepInfo, StepState};

/// Well-known values of [`FlowArtifact::kind`]. Signoff (7A) reads reports by these names.
/// Flows may use other kinds; clients must tolerate unknown ones.
pub mod artifact_kind {
    pub const GDS: &str = "gds";
    pub const DEF: &str = "def";
    pub const ODB: &str = "odb";
    pub const NETLIST: &str = "netlist";
    pub const SDC: &str = "sdc";
    pub const LEF: &str = "lef";
    pub const SPEF: &str = "spef";
    pub const METRICS: &str = "metrics";
    pub const REPORT_STA: &str = "report_sta";
    pub const REPORT_DRC: &str = "report_drc";
    pub const REPORT_LVS: &str = "report_lvs";
    pub const REPORT_ANTENNA: &str = "report_antenna";
    pub const REPORT_POWER: &str = "report_power";
    pub const REPORT_IR: &str = "report_ir";
    pub const LOG: &str = "log";
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepResult {
    pub id: String,
    pub state: StepState,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "FlowMetrics::is_empty")]
    pub metrics: FlowMetrics,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowArtifact {
    pub step: String,
    pub kind: String,
    /// Host path.
    pub path: PathBuf,
}

/// The result of one run. `run.json` is written from it ([`FlowResult::to_run_json`]) in the
/// same shape as `indie_core::RunRecord`, with `op = "flow"`, so `read_run`, `latest_run` and
/// the run history treat it like any other run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FlowResult {
    /// The flow id (`librelane`, `orfs`, `fake`).
    pub flow: String,
    /// The PDK the run used; the class is not stored here: ask the catalogue.
    pub pdk: String,
    /// Every step that ran finished `ok` or `warn` and the run was not cancelled.
    pub ok: bool,
    pub cancelled: bool,
    pub summary: String,
    pub run_dir: PathBuf,
    pub started: DateTime<Local>,
    pub duration_ms: u64,
    pub steps: Vec<StepResult>,
    /// The latest value of each metric over the whole run.
    pub metrics: FlowMetrics,
    pub diagnostics: Vec<Diagnostic>,
    pub artifacts: Vec<FlowArtifact>,
}

impl FlowResult {
    pub fn errors(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count()
    }

    /// The first step that failed.
    pub fn failed_step(&self) -> Option<&StepResult> {
        self.steps.iter().find(|s| s.state == StepState::Fail)
    }

    /// Artifact paths of one kind (e.g. every `report_drc`).
    pub fn artifacts_of(&self, kind: &str) -> Vec<&PathBuf> {
        self.artifacts
            .iter()
            .filter(|a| a.kind == kind)
            .map(|a| &a.path)
            .collect()
    }

    /// The `run.json` object: the keys of `indie_core::RunRecord` (`op`, `ok`, `summary`,
    /// `run_dir`, `started`, `duration_ms`, `commands`, `diagnostics`, `metrics`, `artifacts`)
    /// plus a `flow` object with what is specific to flows.
    pub fn to_run_json(&self) -> Value {
        json!({
            "op": crate::rundir::OP,
            "ok": self.ok,
            "summary": self.summary,
            "run_dir": self.run_dir,
            "started": self.started,
            "duration_ms": self.duration_ms,
            "commands": [],
            "diagnostics": self.diagnostics,
            "metrics": self.metrics.to_json(),
            "artifacts": self.artifacts.iter().map(|a| &a.path).collect::<Vec<_>>(),
            "flow": {
                "id": self.flow,
                "pdk": self.pdk,
                "cancelled": self.cancelled,
                "steps": self.steps,
                "artifacts": self.artifacts,
            },
        })
    }
}

/// Builds a [`FlowResult`] from the events of a run. Real flows feed it every event they emit,
/// so the result and the stream cannot disagree.
#[derive(Debug)]
pub struct ResultBuilder {
    flow: String,
    pdk: String,
    run_dir: PathBuf,
    started: DateTime<Local>,
    clock: std::time::Instant,
    steps: Vec<StepResult>,
    metrics: FlowMetrics,
    diagnostics: Vec<Diagnostic>,
    artifacts: Vec<FlowArtifact>,
    finished: Option<(bool, bool, String)>,
}

impl ResultBuilder {
    pub fn new(flow: &str, pdk: &str, run_dir: PathBuf) -> Self {
        Self {
            flow: flow.into(),
            pdk: pdk.into(),
            run_dir,
            started: Local::now(),
            clock: std::time::Instant::now(),
            steps: Vec::new(),
            metrics: FlowMetrics::default(),
            diagnostics: Vec::new(),
            artifacts: Vec::new(),
            finished: None,
        }
    }

    pub fn observe(&mut self, ev: &FlowEvent) {
        match ev {
            FlowEvent::FlowStarted { steps, .. } => {
                self.steps = steps.iter().map(pending).collect();
            }
            FlowEvent::StepStarted { .. } | FlowEvent::StepLog { .. } => {}
            FlowEvent::StepFinished {
                id,
                state,
                duration_ms,
                metrics,
            } => {
                if let Some(s) = self.steps.iter_mut().find(|s| s.id == *id) {
                    s.state = *state;
                    s.duration_ms = *duration_ms;
                    s.metrics = metrics.clone();
                } else {
                    self.steps.push(StepResult {
                        id: id.clone(),
                        state: *state,
                        duration_ms: *duration_ms,
                        metrics: metrics.clone(),
                    });
                }
                self.metrics.merge(metrics);
            }
            FlowEvent::Diagnostic { diagnostic, .. } => self.diagnostics.push(diagnostic.clone()),
            FlowEvent::Artifact { id, kind, path } => self.artifacts.push(FlowArtifact {
                step: id.clone(),
                kind: kind.clone(),
                path: path.clone(),
            }),
            FlowEvent::FlowFinished {
                ok,
                cancelled,
                summary,
            } => self.finished = Some((*ok, *cancelled, summary.clone())),
        }
    }

    /// Finishes the result. Without a `FlowFinished` event the run counts as failed.
    pub fn build(self) -> FlowResult {
        let (ok, cancelled, summary) = self.finished.unwrap_or((
            false,
            false,
            "the flow ended without reporting a result".into(),
        ));
        FlowResult {
            flow: self.flow,
            pdk: self.pdk,
            ok,
            cancelled,
            summary,
            run_dir: self.run_dir,
            started: self.started,
            duration_ms: self.clock.elapsed().as_millis() as u64,
            steps: self.steps,
            metrics: self.metrics,
            diagnostics: self.diagnostics,
            artifacts: self.artifacts,
        }
    }
}

fn pending(s: &StepInfo) -> StepResult {
    StepResult {
        id: s.id.clone(),
        state: StepState::Pending,
        duration_ms: 0,
        metrics: FlowMetrics::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_collects_steps_metrics_diagnostics_and_artifacts() {
        let mut b = ResultBuilder::new("fake", "sky130A", PathBuf::from("runs/flow/x"));
        b.observe(&FlowEvent::FlowStarted {
            flow: "fake".into(),
            run_dir: PathBuf::from("runs/flow/x"),
            steps: vec![
                StepInfo::new("a", "A", false, ""),
                StepInfo::new("b", "B", false, ""),
            ],
        });
        b.observe(&FlowEvent::StepFinished {
            id: "a".into(),
            state: StepState::Ok,
            duration_ms: 5,
            metrics: FlowMetrics {
                area_um2: Some(10.0),
                ..Default::default()
            },
        });
        b.observe(&FlowEvent::Diagnostic {
            id: "b".into(),
            diagnostic: Diagnostic::new(Severity::Error, "openroad", "boom"),
        });
        b.observe(&FlowEvent::Artifact {
            id: "b".into(),
            kind: artifact_kind::GDS.into(),
            path: PathBuf::from("runs/flow/x/final.gds"),
        });
        b.observe(&FlowEvent::StepFinished {
            id: "b".into(),
            state: StepState::Fail,
            duration_ms: 7,
            metrics: FlowMetrics {
                wns_ns: Some(-1.0),
                ..Default::default()
            },
        });
        b.observe(&FlowEvent::FlowFinished {
            ok: false,
            cancelled: false,
            summary: "b failed".into(),
        });
        let r = b.build();
        assert!(!r.ok);
        assert_eq!(r.failed_step().unwrap().id, "b");
        assert_eq!(r.metrics.area_um2, Some(10.0));
        assert_eq!(r.metrics.wns_ns, Some(-1.0));
        assert_eq!(r.errors(), 1);
        assert_eq!(r.artifacts_of(artifact_kind::GDS).len(), 1);
        assert_eq!(r.steps[0].state, StepState::Ok);
    }

    #[test]
    fn a_run_without_a_final_event_is_a_failure() {
        let r = ResultBuilder::new("fake", "sky130A", PathBuf::from("x")).build();
        assert!(!r.ok);
        assert!(r.summary.contains("without reporting"));
    }

    #[test]
    fn run_json_has_the_run_record_keys() {
        let r = ResultBuilder::new("fake", "sky130A", PathBuf::from("x")).build();
        let v = r.to_run_json();
        let obj = v.as_object().unwrap();
        // The keys of indie_core::RunRecord (crates/indie-core/src/run.rs).
        for key in [
            "op",
            "ok",
            "summary",
            "run_dir",
            "started",
            "duration_ms",
            "commands",
            "diagnostics",
            "metrics",
            "artifacts",
        ] {
            assert!(obj.contains_key(key), "run.json lacks {key}");
        }
        assert_eq!(v["op"], "flow");
        assert_eq!(v["flow"]["id"], "fake");
    }
}
