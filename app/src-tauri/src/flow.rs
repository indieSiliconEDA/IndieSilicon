//! Backend of the flow graph: the RTL-to-GDS flow (`indie-flow`) as Tauri commands. Thin
//! wrappers (ADR-001): the logic is in `indie_flow`; what is repeated here is only the CLI's
//! setup glue (`crates/indie-cli/src/cmd/flow.rs`: PDK paths, Linux workdir, resume run), which
//! belongs in `indie-core` once someone owns both files (see docs/status/6C-flow-graph.md).
//!
//! Every command takes the project `root` and opens the project fresh. A run is identified by
//! the id the front end picks; `flow_cancel` trips its `CancelToken`, which kills the shim's
//! whole process tree (rule 6). Events stream on `indie:flow-event`, one `FlowEvent` per
//! message, tagged with the run id.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, anyhow, bail};
use indie_flow::history::{RunDiff, RunEntry, RunIndex, RunQuery, diff};
use indie_flow::librelane::{LibreLaneFlow, check_runnable, classic_steps, resolve_step_id};
use indie_flow::{
    CancelToken, EngineKind, Flow, FlowConfig, FlowEvent, FlowRequest, FlowResult, LinuxWorkdir,
    PassThrough, StepInfo, rundir,
};
use indie_pdk::{Catalog, OpenOptions, PdkClass, PdkManager};
use indie_project::Project;
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::ops::ActiveRuns;

/// Tauri event carrying one `FlowEvent` of a run started from the flow page.
pub const FLOW_EVENT: &str = "indie:flow-event";

/// Managed state: the cancel tokens of the runs started from the flow page.
#[derive(Default)]
pub struct FlowState {
    runs: Arc<ActiveRuns>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FlowEventPayload {
    pub run_id: String,
    pub event: FlowEvent,
}

fn err_chain(e: &anyhow::Error) -> String {
    format!("{e:#}")
}

async fn blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("background task failed: {e}"))?
}

// ---- steps and PDK ----------------------------------------------------------------------

/// What the page draws before anything runs.
#[derive(Debug, Clone, Serialize)]
pub struct FlowInfo {
    pub flow: String,
    pub pdk: Option<String>,
    pub pdk_class: Option<PdkClass>,
    /// The banner the PDK class requires (rule 5); `None` for a Fab PDK.
    pub banner: Option<String>,
    /// Only a manufacturable PDK may show tapeout UI.
    pub manufacturable: bool,
    pub steps: Vec<StepInfo>,
    /// Why there is nothing to run or draw (no `[pdk]`, flow engine not available yet).
    pub note: Option<String>,
}

pub fn info(project: &Project) -> Result<FlowInfo, anyhow::Error> {
    let Some(section) = project.manifest.pdk.as_ref() else {
        return Ok(FlowInfo {
            flow: "librelane".into(),
            pdk: None,
            pdk_class: None,
            banner: None,
            manufacturable: false,
            steps: classic_steps(),
            note: Some(
                "indie.toml needs a [pdk] section (name = \"sky130A\") to run the flow".into(),
            ),
        });
    };
    let pdk = Catalog::embedded().find(&section.name)?.clone();
    let (flow, steps) = match pdk.flow {
        indie_pdk::Flow::Librelane => ("librelane", classic_steps()),
        indie_pdk::Flow::Orfs => ("orfs", indie_flow::orfs::orfs_steps()),
    };
    // The app starts LibreLane runs only; the ORFS flow (6B) runs from `indie flow`.
    let note = if steps.is_empty() {
        Some(format!(
            "The {flow} flow used by {} is not available yet",
            pdk.name
        ))
    } else if flow == "orfs" {
        Some(format!(
            "{} runs with `indie flow`; the app cannot start the OpenROAD-flow-scripts flow yet",
            pdk.name
        ))
    } else {
        None
    };
    Ok(FlowInfo {
        flow: flow.into(),
        pdk: Some(pdk.name.clone()),
        pdk_class: Some(pdk.class),
        banner: pdk.class.banner().map(str::to_string),
        manufacturable: pdk.class.is_manufacturable(),
        steps,
        note,
    })
}

// ---- running ----------------------------------------------------------------------------

/// What the user asked for: the step ids come from the graph (exact ids).
#[derive(Debug, Clone, Default)]
pub struct RunArgs {
    pub from: Option<String>,
    pub to: Option<String>,
    pub skip: Vec<String>,
}

/// `runs/flow/<name>` for the name in `runs/flow/latest` (what `--from` resumes from).
fn latest_run(project: &Project) -> anyhow::Result<PathBuf> {
    let base = project.runs_dir().join(rundir::OP);
    let name = std::fs::read_to_string(base.join("latest")).map_err(|_| {
        anyhow!("there is no earlier flow run to start from; run the whole flow once first")
    })?;
    let dir = base.join(name.trim());
    if !dir.is_dir() {
        bail!("the latest flow run {} no longer exists", dir.display());
    }
    Ok(dir)
}

/// Builds the real flow and its request, like `indie flow` does. Creates the run directory.
fn prepare(
    project: &Project,
    args: &RunArgs,
    cancel: &CancelToken,
) -> anyhow::Result<(Box<dyn Flow>, FlowRequest)> {
    let pdk_name = project
        .manifest
        .pdk
        .as_ref()
        .map(|p| p.name.clone())
        .ok_or_else(|| anyhow!("indie.toml needs a [pdk] section (name = \"sky130A\")"))?;
    let catalog = Catalog::embedded();
    let pdk = catalog.find(&pdk_name)?;
    let cfg = FlowConfig::from_project(project, pdk, None)?;
    if cfg.engine == EngineKind::Orfs {
        bail!(
            "{} uses the {} engine, which is not available yet",
            pdk.name,
            cfg.engine.id()
        );
    }
    check_runnable(&cfg)?;

    let toolchain = Arc::new(indie_core::toolchain_for(project));
    let ll = toolchain.resolve("librelane").context(
        "LibreLane is not available in any backend. Build the engine image (engine/) or set [backends] librelane in indie.toml",
    )?;
    let linux_root = ll
        .backend
        .to_backend_path(project.root())
        .map_err(|e| anyhow!("{e}"))?;
    let workdir: Arc<dyn LinuxWorkdir> = Arc::new(PassThrough::at(linux_root));
    let handle = workdir.prepare(project, cancel)?;
    let paths = PdkManager::open(
        &toolchain,
        &OpenOptions {
            backend: Some(ll.backend.kind()),
            docker_dir: None,
        },
    )?
    .paths(&pdk.name, Some(&cfg.std_cell_lib), cancel)?;
    let cfg = FlowConfig {
        pdk_paths: Some(paths),
        ..cfg
    };

    let flow = LibreLaneFlow::with_toolchain(toolchain, workdir);
    let steps = flow.steps(&cfg);
    let resolve = |s: &Option<String>| s.as_deref().map(|s| resolve_step_id(&steps, s)).transpose();
    let from_step = resolve(&args.from)?;
    let to_step = resolve(&args.to)?;
    let skip = args
        .skip
        .iter()
        .map(|s| resolve_step_id(&steps, s))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let resume_from = match &from_step {
        Some(id) if steps.first().map(|s| &s.id) != Some(id) => Some(latest_run(project)?),
        _ => None,
    };
    let run_dir = rundir::create(&project.runs_dir())?;
    let req = FlowRequest {
        audit_checkpoint: false,
        recipe: None,
        from_step,
        to_step,
        skip,
        resume_from,
        run_dir,
        workdir: handle,
        config: cfg,
    };
    Ok((Box::new(flow), req))
}

/// Runs `flow`, streams its events and leaves `run.json` (or a note in `log.txt`) in the run
/// directory so the run shows up in the history. `Err` = it could not run at all.
pub fn run_flow(
    flow: &dyn Flow,
    req: FlowRequest,
    cancel: &CancelToken,
    run_id: &str,
    emit: &(dyn Fn(FlowEventPayload) + Sync),
) -> Result<FlowResult, String> {
    let run_dir = req.run_dir.clone();
    let sink = |event: &FlowEvent| {
        emit(FlowEventPayload {
            run_id: run_id.to_string(),
            event: event.clone(),
        })
    };
    match flow.run(req, &sink, cancel) {
        Ok(result) => {
            rundir::write_record(&result).map_err(|e| err_chain(&e))?;
            Ok(result)
        }
        Err(e) => {
            let _ = std::fs::write(run_dir.join("log.txt"), format!("could not run: {e:#}\n"));
            Err(err_chain(&e))
        }
    }
}

// ---- history ----------------------------------------------------------------------------

/// Flow runs of the project, newest first.
pub fn history(project: &Project) -> Vec<RunEntry> {
    let index = RunIndex::scan(&project.runs_dir());
    index
        .list(&RunQuery {
            op: Some(rundir::OP.into()),
            ..Default::default()
        })
        .into_iter()
        .cloned()
        .collect()
}

/// Metric diff of two flow runs given as `flow/<name>`.
pub fn diff_runs(project: &Project, a: &str, b: &str) -> anyhow::Result<RunDiff> {
    let index = RunIndex::scan(&project.runs_dir());
    Ok(diff(index.resolve(a)?, index.resolve(b)?))
}

// ---- Tauri commands ---------------------------------------------------------------------

fn open(root: &str) -> Result<Project, String> {
    Project::discover(Path::new(root)).map_err(|e| format!("{e}"))
}

/// The newest flow run, replayed as events: each step's result and files, then the outcome.
#[derive(Debug, Serialize)]
pub struct LastRun {
    pub run_dir: PathBuf,
    pub events: Vec<FlowEvent>,
}

/// The newest flow run with steps (`runs/flow/latest`), so the page shows a run made outside this
/// window (an autopilot run, the CLI) instead of "not run yet". None when there is none.
#[tauri::command]
pub async fn flow_last(root: String) -> Result<Option<LastRun>, String> {
    blocking(move || Ok(last_run(&open(&root)?.runs_dir()))).await
}

fn last_run(runs_root: &Path) -> Option<LastRun> {
    use indie_flow::result::{FlowArtifact, StepResult};
    let base = runs_root.join(rundir::OP);
    let dir = base.join(std::fs::read_to_string(base.join("latest")).ok()?.trim());
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("run.json")).ok()?).ok()?;
    let flow = &v["flow"];
    let steps: Vec<StepResult> = serde_json::from_value(flow["steps"].clone()).ok()?;
    let artifacts: Vec<FlowArtifact> =
        serde_json::from_value(flow["artifacts"].clone()).unwrap_or_default();
    let mut events: Vec<FlowEvent> = steps
        .into_iter()
        .map(|s| FlowEvent::StepFinished {
            id: s.id,
            state: s.state,
            duration_ms: s.duration_ms,
            metrics: s.metrics,
        })
        .collect();
    events.extend(artifacts.into_iter().map(|a| FlowEvent::Artifact {
        id: a.step,
        kind: a.kind,
        path: a.path,
    }));
    events.push(FlowEvent::FlowFinished {
        ok: v["ok"].as_bool().unwrap_or(false),
        cancelled: flow["cancelled"].as_bool().unwrap_or(false),
        summary: v["summary"].as_str().unwrap_or_default().to_string(),
    });
    Some(LastRun {
        run_dir: dir,
        events,
    })
}

/// The steps and PDK class of the project at `root`. Nothing runs.
#[tauri::command]
pub async fn flow_steps(root: String) -> Result<FlowInfo, String> {
    blocking(move || info(&open(&root)?).map_err(|e| err_chain(&e))).await
}

/// Every catalogue PDK for the project's PDK picker, with `installed` read from the project's
/// Linux backend (`null` when it cannot be reached, so the list still shows).
#[tauri::command]
pub async fn flow_pdks(root: String) -> Result<Vec<indie_pdk::PdkStatus>, String> {
    blocking(move || {
        let toolchain = indie_core::toolchain_for(&open(&root)?);
        let options = OpenOptions {
            backend: None,
            docker_dir: None,
        };
        Ok(PdkManager::open(&toolchain, &options)
            .and_then(|m| m.list(&indie_core::CancelToken::new()))
            .unwrap_or_else(|_| indie_pdk::manager::status_list(Catalog::embedded(), None)))
    })
    .await
}

/// Sets the project's PDK, like `indie pdk use`. Returns the catalogue name written.
#[tauri::command]
pub async fn flow_set_pdk(root: String, name: String) -> Result<String, String> {
    blocking(move || {
        let project = open(&root)?;
        indie_core::pdk::set_project_pdk(project.root(), &name).map_err(|e| err_chain(&e))
    })
    .await
}

/// The clock in `[constraints]` and the top module's inputs, like `indie constraints`.
#[tauri::command]
pub async fn flow_clock(root: String) -> Result<indie_core::constraints::ClockInfo, String> {
    blocking(move || Ok(indie_core::constraints::clock_info(&open(&root)?))).await
}

/// Sets the clock in `[constraints]`, like `indie constraints --clock-port --period-ns`.
#[tauri::command]
pub async fn flow_set_clock(
    root: String,
    clock_port: String,
    clock_period_ns: f64,
) -> Result<indie_project::ConstraintsSection, String> {
    blocking(move || {
        let project = open(&root)?;
        indie_core::constraints::set_clock(project.root(), &clock_port, clock_period_ns, None)
            .map_err(|e| err_chain(&e))
    })
    .await
}

/// Runs the flow (`from`/`to`/`skip` are step ids). Events stream on [`FLOW_EVENT`]; the
/// result is also written to `runs/flow/<timestamp>/run.json`.
#[tauri::command]
pub async fn flow_run(
    app: AppHandle,
    state: State<'_, FlowState>,
    root: String,
    run_id: String,
    from: Option<String>,
    to: Option<String>,
    skip: Vec<String>,
) -> Result<FlowResult, String> {
    let runs = state.runs.clone();
    blocking(move || {
        let project = open(&root)?;
        let cancel = runs.start(&run_id).map_err(|e| err_chain(&e))?;
        let emit = move |p: FlowEventPayload| {
            let _ = app.emit(FLOW_EVENT, p);
        };
        let out = prepare(&project, &RunArgs { from, to, skip }, &cancel)
            .map_err(|e| err_chain(&e))
            .and_then(|(flow, req)| run_flow(flow.as_ref(), req, &cancel, &run_id, &emit));
        runs.finish(&run_id);
        out
    })
    .await
}

/// Cancels a run started here; its process tree is killed. False when it already finished.
#[tauri::command]
pub fn flow_cancel(state: State<'_, FlowState>, run_id: String) -> bool {
    state.runs.cancel(&run_id)
}

/// The flow runs of the project, newest first (the history sidebar).
#[tauri::command]
pub async fn flow_runs(root: String) -> Result<Vec<RunEntry>, String> {
    blocking(move || Ok(history(&open(&root)?))).await
}

/// Metric diff of two flow runs (`flow/<name>` ids from `flow_runs`).
#[tauri::command]
pub async fn flow_diff(root: String, a: String, b: String) -> Result<RunDiff, String> {
    blocking(move || diff_runs(&open(&root)?, &a, &b).map_err(|e| err_chain(&e))).await
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::time::Duration;

    use indie_flow::fake::{FakeFlow, sample_request};
    use indie_flow::{FlowEvent, StepState};

    use super::*;

    fn run(
        flow: &FakeFlow,
        req: FlowRequest,
        cancel: &CancelToken,
    ) -> (Vec<FlowEvent>, Result<FlowResult, String>) {
        let seen = Mutex::new(Vec::new());
        let out = run_flow(flow, req, cancel, "r1", &|p| {
            assert_eq!(p.run_id, "r1");
            seen.lock().unwrap().push(p.event)
        });
        (seen.into_inner().unwrap(), out)
    }

    fn request(root: &Path) -> FlowRequest {
        sample_request(rundir::create(root).unwrap())
    }

    #[test]
    fn events_stream_in_order_and_the_record_lands_in_the_history() {
        let root = tempfile::tempdir().unwrap();
        let (events, out) = run(
            &FakeFlow::sample(),
            request(root.path()),
            &CancelToken::new(),
        );
        let result = out.unwrap();
        assert!(result.ok);
        assert!(
            matches!(events.first(), Some(FlowEvent::FlowStarted { steps, .. }) if steps.len() == 8)
        );
        assert!(matches!(
            events.last(),
            Some(FlowEvent::FlowFinished { ok: true, .. })
        ));
        // one started and one finished per step, finished never before started
        let finished = events
            .iter()
            .filter(|e| matches!(e, FlowEvent::StepFinished { .. }))
            .count();
        assert_eq!(finished, 8);

        let index = RunIndex::scan(root.path());
        let runs = index.list(&RunQuery {
            op: Some("flow".into()),
            ..Default::default()
        });
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].status.as_str(), "ok");
    }

    #[test]
    fn the_newest_run_is_replayed_as_step_results_and_an_outcome() {
        let root = tempfile::tempdir().unwrap();
        assert!(last_run(root.path()).is_none());
        let flow = FakeFlow::sample_failing_at("OpenROAD.CTS", "clock tree failed");
        let (_, out) = run(&flow, request(root.path()), &CancelToken::new());
        let result = out.unwrap();
        let last = last_run(root.path()).unwrap();
        assert_eq!(last.run_dir, result.run_dir);
        let cts = last.events.iter().find_map(|e| match e {
            FlowEvent::StepFinished { id, state, .. } if id == "OpenROAD.CTS" => Some(*state),
            _ => None,
        });
        assert_eq!(cts, Some(StepState::Fail));
        assert!(matches!(
            last.events.last(),
            Some(FlowEvent::FlowFinished { ok: false, .. })
        ));
    }

    #[test]
    fn a_failed_step_is_a_result_not_an_error_and_later_steps_are_skipped() {
        let root = tempfile::tempdir().unwrap();
        let flow = FakeFlow::sample_failing_at("OpenROAD.CTS", "clock tree failed");
        let (events, out) = run(&flow, request(root.path()), &CancelToken::new());
        let result = out.unwrap();
        assert!(!result.ok);
        assert_eq!(result.failed_step().unwrap().id, "OpenROAD.CTS");
        let state_of = |id: &str| {
            events.iter().find_map(|e| match e {
                FlowEvent::StepFinished { id: i, state, .. } if i == id => Some(*state),
                _ => None,
            })
        };
        assert_eq!(state_of("OpenROAD.Floorplan"), Some(StepState::Ok));
        assert_eq!(state_of("OpenROAD.CTS"), Some(StepState::Fail));
        assert_eq!(state_of("Netgen.LVS"), Some(StepState::Skipped));
    }

    #[test]
    fn cancel_stops_the_run_and_it_is_recorded_as_cancelled() {
        let root = tempfile::tempdir().unwrap();
        let flow = FakeFlow::sample().with_delay(Duration::from_millis(200));
        let cancel = CancelToken::new();
        let c = cancel.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(250));
            c.cancel();
        });
        let (events, out) = run(&flow, request(root.path()), &cancel);
        t.join().unwrap();
        let result = out.unwrap();
        assert!(result.cancelled && !result.ok);
        assert!(matches!(
            events.last(),
            Some(FlowEvent::FlowFinished {
                cancelled: true,
                ..
            })
        ));
        let index = RunIndex::scan(root.path());
        assert_eq!(index.entries[0].status.as_str(), "cancelled");
    }

    #[test]
    fn a_bad_request_is_an_error_and_leaves_a_note() {
        let root = tempfile::tempdir().unwrap();
        let mut req = request(root.path());
        let dir = req.run_dir.clone();
        req.to_step = Some("Nope".into());
        let (events, out) = run(&FakeFlow::sample(), req, &CancelToken::new());
        assert!(out.is_err());
        assert!(events.is_empty());
        assert!(
            std::fs::read_to_string(dir.join("log.txt"))
                .unwrap()
                .contains("could not run")
        );
    }

    fn project_with_pdk(pdk: &str) -> (tempfile::TempDir, Project) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("indie.toml"),
            format!(
                "[project]\nname = \"t\"\ntop = \"top\"\n[sources]\nrtl = [\"rtl/*.v\"]\n[pdk]\nname = \"{pdk}\"\n"
            ),
        )
        .unwrap();
        let p = Project::discover(dir.path()).unwrap();
        (dir, p)
    }

    #[test]
    fn learning_pdk_gets_its_banner_and_never_the_manufacturable_flag() {
        let (_d, p) = project_with_pdk("asap7");
        let i = info(&p).unwrap();
        assert_eq!(i.pdk_class, Some(PdkClass::Learning));
        assert!(!i.manufacturable);
        assert_eq!(
            i.banner.as_deref(),
            Some("Predictive PDK, not manufacturable")
        );
        assert_eq!(i.steps.len(), 6, "the ORFS steps");
        assert!(i.note.is_some(), "the app cannot start ORFS yet");

        let (_d, p) = project_with_pdk("sky130A");
        let i = info(&p).unwrap();
        assert!(i.manufacturable && i.banner.is_none());
        assert_eq!(i.steps.len(), 80);
    }

    #[test]
    fn diff_of_two_runs_names_a_changed_metric() {
        let root = tempfile::tempdir().unwrap();
        let mut ids = Vec::new();
        for flow in [
            FakeFlow::sample(),
            FakeFlow::sample_failing_at("OpenROAD.CTS", "x"),
        ] {
            let req = request(root.path());
            ids.push(format!(
                "flow/{}",
                req.run_dir.file_name().unwrap().to_string_lossy()
            ));
            run(&flow, req, &CancelToken::new()).1.unwrap();
        }
        let index = RunIndex::scan(root.path());
        let d = diff(
            index.resolve(&ids[0]).unwrap(),
            index.resolve(&ids[1]).unwrap(),
        );
        assert!(d.status_changed);
    }

    // ---- fixtures shared with the TypeScript tests ---------------------------------------
    //
    // The JSON in app/src/features/flow/fixtures/ is written by these tests (FakeFlow events,
    // history rows, a diff, the page info) and parsed by the Vitest suite, so a change on either
    // side fails loudly. Regenerate with `UPDATE_FIXTURES=1 cargo test -p indie-app flow::`.

    fn check_fixture(name: &str, actual: &serde_json::Value) {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/features/flow/fixtures");
        let path = dir.join(name);
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::create_dir_all(&dir).unwrap();
            let mut text = serde_json::to_string_pretty(actual).unwrap();
            text.push('\n');
            std::fs::write(&path, text).unwrap();
            return;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
            panic!(
                "missing fixture {}: {e}. Run with UPDATE_FIXTURES=1.",
                path.display()
            )
        });
        let expected: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            actual, &expected,
            "{name} drifted from the Rust type; regenerate with UPDATE_FIXTURES=1 and update features/flow/types.ts"
        );
    }

    /// The events a `FakeFlow` run streams, as the app receives them (`{run_id, event}`), with
    /// the wall-clock durations replaced so the fixture is stable. `cancel_at` cancels the run
    /// when that step starts.
    fn event_fixture(
        flow: &FakeFlow,
        req: impl FnOnce(PathBuf) -> FlowRequest,
        cancel_at: Option<&str>,
    ) -> serde_json::Value {
        let cancel = CancelToken::new();
        let seen = Mutex::new(Vec::new());
        let req = req(PathBuf::from("/proj/runs/flow/20261130-120000"));
        flow.run(
            req,
            &|e| {
                if matches!(e, FlowEvent::StepStarted { id } if Some(id.as_str()) == cancel_at) {
                    cancel.cancel();
                }
                let mut e = e.clone();
                if let FlowEvent::StepFinished {
                    duration_ms, state, ..
                } = &mut e
                {
                    *duration_ms = if *state == StepState::Skipped {
                        0
                    } else {
                        1500
                    };
                }
                seen.lock().unwrap().push(FlowEventPayload {
                    run_id: "r1".into(),
                    event: e,
                });
            },
            &cancel,
        )
        .unwrap();
        let mut v = serde_json::to_value(seen.into_inner().unwrap()).unwrap();
        // `run_dir.join(file)` uses the host separator: keep the fixture identical on every OS.
        for p in v.as_array_mut().unwrap() {
            if let Some(path) = p["event"]["path"].as_str() {
                p["event"]["path"] = path.replace('\\', "/").into();
            }
        }
        v
    }

    #[test]
    fn fixture_events_of_a_full_run() {
        check_fixture(
            "events_ok.json",
            &event_fixture(&FakeFlow::sample(), sample_request, None),
        );
    }

    #[test]
    fn fixture_events_of_a_run_that_fails_in_cts() {
        let flow = FakeFlow::sample_failing_at("OpenROAD.CTS", "clock tree failed");
        check_fixture(
            "events_fail.json",
            &event_fixture(&flow, sample_request, None),
        );
    }

    #[test]
    fn fixture_events_of_a_run_cancelled_in_global_placement() {
        let flow = FakeFlow::sample().with_delay(Duration::from_millis(20));
        check_fixture(
            "events_cancel.json",
            &event_fixture(&flow, sample_request, Some("OpenROAD.GlobalPlacement")),
        );
    }

    #[test]
    fn fixture_events_of_a_rerun_from_cts_with_lvs_skipped() {
        let req = |dir| {
            let mut r = sample_request(dir);
            r.from_step = Some("OpenROAD.CTS".into());
            r.skip = vec!["Netgen.LVS".into()];
            r.resume_from = Some(PathBuf::from("/proj/runs/flow/20261130-110000"));
            r
        };
        check_fixture(
            "events_rerun_cts.json",
            &event_fixture(&FakeFlow::sample(), req, None),
        );
    }

    fn write_run(root: &Path, name: &str, ok: bool, wns: f64, area: f64) {
        let dir = root.join("runs/flow").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let record = serde_json::json!({
            "op": "flow", "ok": ok, "summary": if ok { "flow finished" } else { "step OpenROAD.CTS failed" },
            "run_dir": dir, "started": format!("2026-11-30T{}:{}:{}+00:00", &name[9..11], &name[11..13], &name[13..15]),
            "duration_ms": 61000, "commands": [], "diagnostics": [],
            "metrics": {"wns_ns": wns, "area_um2": area}, "artifacts": [],
        });
        std::fs::write(dir.join("run.json"), record.to_string()).unwrap();
    }

    #[test]
    fn fixture_history_and_diff_of_two_runs() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("indie.toml"),
            "[project]
name = \"t\"
top = \"top\"
[sources]
rtl = [\"rtl/*.v\"]
",
        )
        .unwrap();
        let project = Project::discover(tmp.path()).unwrap();
        write_run(tmp.path(), "20261130-100000", true, 0.35, 4200.0);
        write_run(tmp.path(), "20261130-110000", false, -0.12, 4310.0);
        let mut runs = serde_json::to_value(history(&project)).unwrap();
        for r in runs.as_array_mut().unwrap() {
            r["dir"] = format!("/proj/runs/flow/{}", r["name"].as_str().unwrap()).into();
            r["started"] = serde_json::Value::Null; // local time zone of the machine
        }
        check_fixture("runs.json", &runs);

        let d = diff_runs(&project, "flow/20261130-100000", "flow/20261130-110000").unwrap();
        let mut d = serde_json::to_value(d).unwrap();
        d["a"]["started"] = serde_json::Value::Null;
        d["b"]["started"] = serde_json::Value::Null;
        check_fixture("diff.json", &d);
    }

    #[test]
    fn fixture_info_of_a_fab_and_a_learning_project() {
        for (pdk, name) in [
            ("sky130A", "info_fab.json"),
            ("asap7", "info_learning.json"),
        ] {
            let (_d, p) = project_with_pdk(pdk);
            let mut v = serde_json::to_value(info(&p).unwrap()).unwrap();
            // the full LibreLane list is long and covered above; keep the first few
            if let Some(a) = v["steps"].as_array_mut() {
                a.truncate(3);
            }
            check_fixture(name, &v);
        }
    }
}
