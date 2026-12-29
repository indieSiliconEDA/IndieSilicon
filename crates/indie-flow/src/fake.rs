//! `FakeFlow`: a flow that plays a script. UI, CLI and agent-tool tests use it instead of real
//! tools (feature `test-util`; clients add
//! `indie-flow = { workspace = true, features = ["test-util"] }` under `[dev-dependencies]`).
//! It writes nothing to disk and starts no process.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Result;
use indie_exec::CancelToken;
use indie_pdk::PdkClass;
use indie_tools::{Diagnostic, Severity};

use crate::config::{DesignInputs, EngineKind, FlowConfig};
use crate::event::{FlowEvent, FlowSink};
use crate::flow::Flow;
use crate::metrics::FlowMetrics;
use crate::plan::{StepAction, plan_steps};
use crate::request::FlowRequest;
use crate::result::{FlowResult, ResultBuilder, artifact_kind};
use crate::step::{StepInfo, StepState};
use crate::workdir::WorkdirHandle;

/// What one scripted step does when it runs.
#[derive(Debug, Clone)]
pub struct FakeStep {
    pub info: StepInfo,
    /// How the step ends: `Ok`, `Warn` or `Fail`.
    pub outcome: StepState,
    pub log: Vec<String>,
    pub metrics: FlowMetrics,
    pub diagnostics: Vec<Diagnostic>,
    /// `(kind, file name)`; the path is `<run_dir>/<file name>`.
    pub artifacts: Vec<(String, String)>,
}

impl FakeStep {
    pub fn new(id: &str, name: &str, optional: bool) -> Self {
        Self {
            info: StepInfo::new(id, name, optional, &format!("Scripted step {name}.")),
            outcome: StepState::Ok,
            log: vec![format!("[{id}] starting"), format!("[{id}] done")],
            metrics: FlowMetrics::default(),
            diagnostics: Vec::new(),
            artifacts: Vec::new(),
        }
    }

    pub fn metrics(mut self, key: &str, value: f64) -> Self {
        self.metrics.set(key, value);
        self
    }

    pub fn artifact(mut self, kind: &str, file: &str) -> Self {
        self.artifacts.push((kind.into(), file.into()));
        self
    }

    pub fn warn(mut self, message: &str) -> Self {
        self.outcome = StepState::Warn;
        self.diagnostics
            .push(Diagnostic::new(Severity::Warning, "fake", message));
        self
    }

    pub fn fail(mut self, message: &str) -> Self {
        self.outcome = StepState::Fail;
        self.log.push(format!("[error] {message}"));
        self.diagnostics
            .push(Diagnostic::new(Severity::Error, "fake", message));
        self
    }
}

#[derive(Debug, Clone)]
pub struct FakeFlow {
    id: String,
    steps: Vec<FakeStep>,
    delay: Duration,
}

impl FakeFlow {
    pub fn new(id: &str, steps: Vec<FakeStep>) -> Self {
        Self {
            id: id.into(),
            steps,
            delay: Duration::ZERO,
        }
    }

    /// Eight steps shaped like a LibreLane classic flow (names illustrative, not the real step
    /// list), with plausible metrics on the way.
    pub fn sample() -> Self {
        Self::new(
            "fake",
            vec![
                FakeStep::new("Yosys.Synthesis", "Synthesis", false)
                    .metrics("area_um2", 4200.0)
                    .artifact(artifact_kind::NETLIST, "synth.v"),
                FakeStep::new("OpenROAD.Floorplan", "Floorplan", false).metrics("util_pct", 40.0),
                FakeStep::new("OpenROAD.GlobalPlacement", "Global placement", false),
                FakeStep::new("OpenROAD.CTS", "Clock tree synthesis", false)
                    .metrics("whs_ns", 0.12),
                FakeStep::new("OpenROAD.DetailedRouting", "Detailed routing", false)
                    .metrics("wirelength_um", 15234.0)
                    .metrics("wns_ns", 0.35),
                FakeStep::new("Magic.StreamOut", "GDS stream-out", false)
                    .artifact(artifact_kind::GDS, "final.gds"),
                FakeStep::new("Magic.DRC", "DRC", true)
                    .metrics("drc_count", 0.0)
                    .artifact(artifact_kind::REPORT_DRC, "drc.rpt"),
                FakeStep::new("Netgen.LVS", "LVS", true)
                    .artifact(artifact_kind::REPORT_LVS, "lvs.rpt"),
            ],
        )
    }

    /// The sample flow, but `id` fails.
    pub fn sample_failing_at(id: &str, message: &str) -> Self {
        let mut f = Self::sample();
        for s in &mut f.steps {
            if s.info.id == id {
                *s = s.clone().fail(message);
            }
        }
        f
    }

    /// Sleep this long inside every step (cancel-aware), for tests of cancellation and of UI
    /// progress.
    pub fn with_delay(mut self, d: Duration) -> Self {
        self.delay = d;
        self
    }

    fn sleep(&self, cancel: &CancelToken) {
        let end = Instant::now() + self.delay;
        while Instant::now() < end && !cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(5).min(self.delay));
        }
    }
}

impl Flow for FakeFlow {
    fn id(&self) -> &str {
        &self.id
    }

    fn steps(&self, _cfg: &FlowConfig) -> Vec<StepInfo> {
        self.steps.iter().map(|s| s.info.clone()).collect()
    }

    fn run(
        &self,
        req: FlowRequest,
        events: FlowSink<'_>,
        cancel: &CancelToken,
    ) -> Result<FlowResult> {
        let infos = self.steps(&req.config);
        let plan = plan_steps(&infos, &req)?;
        let mut builder = ResultBuilder::new(&self.id, &req.config.pdk, req.run_dir.clone());
        let emit = |ev: FlowEvent, b: &mut ResultBuilder| {
            events(&ev);
            b.observe(&ev);
        };
        emit(
            FlowEvent::FlowStarted {
                flow: self.id.clone(),
                run_dir: req.run_dir.clone(),
                steps: infos,
            },
            &mut builder,
        );

        let skipped = |id: &str| FlowEvent::StepFinished {
            id: id.to_string(),
            state: StepState::Skipped,
            duration_ms: 0,
            metrics: FlowMetrics::default(),
        };
        let mut failed: Option<String> = None;
        let mut cancelled = false;
        for planned in &plan {
            let id = planned.step.id.as_str();
            if planned.action != StepAction::Run || failed.is_some() || cancelled {
                emit(skipped(id), &mut builder);
                continue;
            }
            if cancel.is_cancelled() {
                cancelled = true;
                emit(skipped(id), &mut builder);
                continue;
            }
            let script = self
                .steps
                .iter()
                .find(|s| s.info.id == id)
                .expect("the plan was built from these steps");
            let t0 = Instant::now();
            emit(FlowEvent::StepStarted { id: id.into() }, &mut builder);
            for line in &script.log {
                emit(
                    FlowEvent::StepLog {
                        id: id.into(),
                        line: line.clone(),
                    },
                    &mut builder,
                );
            }
            for d in &script.diagnostics {
                emit(
                    FlowEvent::Diagnostic {
                        id: id.into(),
                        diagnostic: d.clone(),
                    },
                    &mut builder,
                );
            }
            for (kind, file) in &script.artifacts {
                emit(
                    FlowEvent::Artifact {
                        id: id.into(),
                        kind: kind.clone(),
                        path: req.run_dir.join(file),
                    },
                    &mut builder,
                );
            }
            self.sleep(cancel);
            let state = if cancel.is_cancelled() {
                cancelled = true;
                StepState::Skipped
            } else {
                script.outcome
            };
            if state == StepState::Fail {
                failed = Some(id.to_string());
            }
            emit(
                FlowEvent::StepFinished {
                    id: id.into(),
                    state,
                    duration_ms: t0.elapsed().as_millis() as u64,
                    metrics: if state.succeeded() {
                        script.metrics.clone()
                    } else {
                        FlowMetrics::default()
                    },
                },
                &mut builder,
            );
        }

        let (ok, summary) = match (&failed, cancelled) {
            (_, true) => (false, "cancelled".to_string()),
            (Some(id), _) => (false, format!("step {id} failed")),
            (None, _) => (true, "flow finished".to_string()),
        };
        emit(
            FlowEvent::FlowFinished {
                ok,
                cancelled,
                summary,
            },
            &mut builder,
        );
        Ok(builder.build())
    }
}

/// A request for [`FakeFlow`] (and for tests of anything that takes a `FlowRequest`): sky130A,
/// a `Fab` class, no sources, the whole flow.
pub fn sample_request(run_dir: PathBuf) -> FlowRequest {
    sample_request_for(run_dir, "sky130A", PdkClass::Fab)
}

/// Like [`sample_request`] with a chosen PDK name and class (for example `asap7` and
/// `PdkClass::Learning`, to test that a Learning run is never called ready).
pub fn sample_request_for(run_dir: PathBuf, pdk: &str, class: PdkClass) -> FlowRequest {
    FlowRequest {
        from_step: None,
        to_step: None,
        skip: Vec::new(),
        resume_from: None,
        audit_checkpoint: false,
        recipe: None,
        run_dir,
        workdir: WorkdirHandle {
            kind: "pass-through".into(),
            host_root: PathBuf::from("project"),
            linux_root: "/work".into(),
        },
        config: FlowConfig {
            engine: EngineKind::Librelane,
            design: DesignInputs {
                top: "top".into(),
                sources: Vec::new(),
                include_dirs: Vec::new(),
                clock_port: "clk".into(),
                clock_period_ns: 10.0,
            },
            pdk: pdk.into(),
            pdk_class: class,
            std_cell_lib: String::new(),
            pdk_paths: None,
            engine_config: Default::default(),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    fn collect(
        flow: &FakeFlow,
        req: FlowRequest,
        cancel: &CancelToken,
    ) -> (Vec<FlowEvent>, FlowResult) {
        let seen = Mutex::new(Vec::new());
        let result = flow
            .run(req, &|e| seen.lock().unwrap().push(e.clone()), cancel)
            .unwrap();
        (seen.into_inner().unwrap(), result)
    }

    #[test]
    fn full_run_emits_events_in_order_and_a_matching_result() {
        let (events, result) = collect(
            &FakeFlow::sample(),
            sample_request(PathBuf::from("runs/flow/x")),
            &CancelToken::new(),
        );
        assert!(
            matches!(events.first(), Some(FlowEvent::FlowStarted { steps, .. }) if steps.len() == 8)
        );
        assert!(matches!(
            events.last(),
            Some(FlowEvent::FlowFinished { ok: true, .. })
        ));
        // Every step: started, then finished, and never interleaved.
        let mut open: Option<String> = None;
        let mut finished = Vec::new();
        for e in &events {
            match e {
                FlowEvent::StepStarted { id } => {
                    assert!(open.is_none(), "{id} started while {open:?} was running");
                    open = Some(id.clone());
                }
                FlowEvent::StepFinished { id, .. } => {
                    assert_eq!(open.take().as_deref(), Some(id.as_str()));
                    finished.push(id.clone());
                }
                other => {
                    if let Some(id) = other.step_id() {
                        assert_eq!(open.as_deref(), Some(id), "{other:?}");
                    }
                }
            }
        }
        assert_eq!(finished.len(), 8);
        assert_eq!(finished[0], "Yosys.Synthesis");
        assert!(result.ok && !result.cancelled);
        assert_eq!(result.steps.len(), 8);
        assert!(result.steps.iter().all(|s| s.state == StepState::Ok));
        assert_eq!(result.metrics.area_um2, Some(4200.0));
        assert_eq!(result.metrics.drc_count, Some(0));
        assert_eq!(
            result.artifacts_of(artifact_kind::GDS),
            vec![&PathBuf::from("runs/flow/x").join("final.gds")]
        );
    }

    #[test]
    fn a_failing_step_skips_the_rest() {
        let flow = FakeFlow::sample_failing_at("OpenROAD.CTS", "no clock found");
        let (events, result) = collect(
            &flow,
            sample_request(PathBuf::from("r")),
            &CancelToken::new(),
        );
        assert!(!result.ok);
        assert_eq!(result.failed_step().unwrap().id, "OpenROAD.CTS");
        let states: Vec<_> = result.steps.iter().map(|s| s.state).collect();
        assert_eq!(&states[..3], &[StepState::Ok, StepState::Ok, StepState::Ok]);
        assert_eq!(states[3], StepState::Fail);
        assert!(states[4..].iter().all(|s| *s == StepState::Skipped));
        assert_eq!(result.errors(), 1);
        assert!(matches!(
            events.last(),
            Some(FlowEvent::FlowFinished {
                ok: false,
                cancelled: false,
                ..
            })
        ));
        // Skipped steps are finished without being started.
        let started = events
            .iter()
            .filter(|e| matches!(e, FlowEvent::StepStarted { .. }))
            .count();
        assert_eq!(started, 4);
    }

    #[test]
    fn from_to_and_skip_follow_the_plan() {
        let mut req = sample_request(PathBuf::from("r"));
        req.from_step = Some("OpenROAD.CTS".into());
        req.resume_from = Some(PathBuf::from("runs/flow/old"));
        req.to_step = Some("Magic.StreamOut".into());
        req.skip = vec!["Magic.DRC".into()];
        let (events, result) = collect(&FakeFlow::sample(), req, &CancelToken::new());
        let started: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                FlowEvent::StepStarted { id } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            started,
            [
                "OpenROAD.CTS",
                "OpenROAD.DetailedRouting",
                "Magic.StreamOut"
            ]
        );
        assert!(result.ok);
        assert_eq!(result.steps[0].state, StepState::Skipped); // reused
        assert_eq!(result.steps[6].state, StepState::Skipped); // skipped by the user
    }

    #[test]
    fn a_bad_request_is_an_error_and_sends_no_event() {
        let mut req = sample_request(PathBuf::from("r"));
        req.skip = vec!["Yosys.Synthesis".into()];
        let seen = Mutex::new(0);
        let r = FakeFlow::sample().run(req, &|_| *seen.lock().unwrap() += 1, &CancelToken::new());
        assert!(r.unwrap_err().to_string().contains("not optional"));
        assert_eq!(*seen.lock().unwrap(), 0);
    }

    #[test]
    fn cancel_stops_the_run_and_is_reported() {
        let cancel = CancelToken::new();
        let seen = Mutex::new(Vec::new());
        let flow = FakeFlow::sample().with_delay(Duration::from_millis(30));
        let c = cancel.clone();
        let result = flow
            .run(
                sample_request(PathBuf::from("r")),
                &|e| {
                    if matches!(e, FlowEvent::StepStarted { id } if id == "OpenROAD.Floorplan") {
                        c.cancel();
                    }
                    seen.lock().unwrap().push(e.clone());
                },
                &cancel,
            )
            .unwrap();
        assert!(!result.ok && result.cancelled);
        assert_eq!(result.steps[0].state, StepState::Ok);
        assert!(
            result.steps[2..]
                .iter()
                .all(|s| s.state == StepState::Skipped)
        );
        let events = seen.into_inner().unwrap();
        assert!(matches!(
            events.last(),
            Some(FlowEvent::FlowFinished {
                cancelled: true,
                ..
            })
        ));
    }
}
