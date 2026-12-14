//! Tauri commands: thin wrappers over `indie-core` (ADR-001). Blocking work (tool
//! discovery, file IO, tool runs) happens on Tauri's blocking pool, never on the UI
//! thread.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use indie_core::doctor::{self, BackendStatus, DoctorReport};
use indie_core::{Event, RunRecord, Toolchain, Workspace};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::files::{self, TreeNode};
use crate::ops::{ActiveRuns, Op};

/// Tauri event carrying one streamed core event, see [`RunEventPayload`].
pub const RUN_EVENT: &str = "indie:run-event";
/// Tauri event emitted once per run when it ends, see [`RunFinishedPayload`].
pub const RUN_FINISHED: &str = "indie:run-finished";

#[derive(Default)]
pub struct AppState {
    workspace: Mutex<Option<Arc<Workspace>>>,
    runs: ActiveRuns,
}

impl AppState {
    fn workspace(&self) -> Result<Arc<Workspace>, String> {
        self.workspace
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| "no project is open".to_string())
    }

    fn set_workspace(&self, ws: Option<Arc<Workspace>>) {
        *self.workspace.lock().unwrap_or_else(|e| e.into_inner()) = ws;
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectInfo {
    pub name: String,
    pub root: String,
    pub top: String,
    pub backends: Vec<BackendStatus>,
    /// `[sim]` is set up (the Run button simulates).
    pub has_sim: bool,
    /// `[test]` (cocotb) is set up: without `[sim]`, Run runs these tests.
    pub has_tests: bool,
    /// The simulation testbench's top module (`[sim] top`), if any.
    pub sim_top: Option<String>,
    /// Where the files live when the project is inside a WSL distro (the engine): the distro and the Linux path.
    pub engine: Option<EngineLocation>,
}

/// A project stored inside a WSL distro: `distro` and the path as Linux sees it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EngineLocation {
    pub distro: String,
    pub path: String,
}

/// The distro and Linux path of a project root on a WSL disk, `None` for a Windows drive.
pub fn engine_location(root: &str) -> Option<EngineLocation> {
    indie_exec::wsl::engine_location(root).map(|(distro, path)| EngineLocation { distro, path })
}

#[derive(Debug, Clone, Serialize)]
pub struct TemplateInfo {
    pub name: String,
    pub description: String,
}

/// One streamed core event, tagged with the id the UI chose for the run.
#[derive(Debug, Clone, Serialize)]
pub struct RunEventPayload {
    pub run_id: String,
    pub event: Event,
}

/// The end of a run. Exactly one of `record` and `error` is set. `record.ok == false` with
/// a record means the operation ran and failed (or was cancelled); `error` means it could
/// not run at all.
#[derive(Debug, Clone, Serialize)]
pub struct RunFinishedPayload {
    pub run_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record: Option<RunRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn err(e: impl std::fmt::Display) -> String {
    // `{:#}` on anyhow errors prints the whole cause chain on one line.
    format!("{e}")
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

fn project_info(ws: &Workspace) -> ProjectInfo {
    ProjectInfo {
        name: ws.project.name().to_string(),
        root: ws.project.root().to_string_lossy().into_owned(),
        top: ws.project.manifest.project.top.clone(),
        has_sim: ws.project.manifest.sim.is_some(),
        has_tests: ws.project.manifest.test.is_some(),
        sim_top: ws.project.manifest.sim.as_ref().map(|s| s.top.clone()),
        engine: engine_location(&ws.project.root().to_string_lossy()),
        backends: ws
            .toolchain
            .backends()
            .iter()
            .map(|b| BackendStatus {
                label: b.label(),
                available: b.is_available(),
            })
            .collect(),
    }
}

/// Opens the project containing `dir` (the nearest `indie.toml` upwards).
#[tauri::command]
pub async fn open_project(state: State<'_, AppState>, dir: String) -> Result<ProjectInfo, String> {
    // A Linux path (`/home/me/chip`) names a project inside the WSL engine; Windows opens it through \\wsl.localhost.
    let dir = blocking(move || {
        Ok(PathBuf::from(indie_exec::wsl::normalize_project_input(
            &dir,
        )))
    })
    .await?;
    let ws = blocking(move || Workspace::open(&dir).map_err(|e| err_chain(&e))).await?;
    let ws = Arc::new(ws);
    let info = {
        let ws = ws.clone();
        blocking(move || Ok(project_info(&ws))).await?
    };
    state.set_workspace(Some(ws));
    Ok(info)
}

/// Where the "Engine files" browser starts: the engine user's home as a Windows path, or none off Windows.
#[tauri::command]
pub async fn engine_files_dir() -> Result<Option<String>, String> {
    blocking(|| Ok(indie_exec::wsl::engine_files_dir())).await
}

#[tauri::command]
pub fn list_templates() -> Vec<TemplateInfo> {
    indie_project::templates::TEMPLATES
        .iter()
        .map(|(name, description)| TemplateInfo {
            name: (*name).to_string(),
            description: (*description).to_string(),
        })
        .collect()
}

/// Creates `<parent>/<name>` from a template and opens it.
#[tauri::command]
pub async fn new_project(
    state: State<'_, AppState>,
    parent: String,
    name: String,
    template: String,
) -> Result<ProjectInfo, String> {
    let dir = Path::new(&parent).join(&name);
    let create_dir = dir.clone();
    blocking(move || indie_project::templates::create(&create_dir, &name, &template).map_err(err))
        .await?;
    open_project(state, dir.to_string_lossy().into_owned()).await
}

#[tauri::command]
pub async fn project_tree(state: State<'_, AppState>) -> Result<Vec<TreeNode>, String> {
    let ws = state.workspace()?;
    blocking(move || files::project_tree(ws.project.root()).map_err(|e| err_chain(&e))).await
}

/// Reads a project file for the editor. `path` is relative to the project root or an
/// absolute path inside it.
#[tauri::command]
pub async fn read_file(state: State<'_, AppState>, path: String) -> Result<String, String> {
    let ws = state.workspace()?;
    blocking(move || files::read_file(ws.project.root(), &path).map_err(|e| err_chain(&e))).await
}

/// Saves a project file. Called only by the human's editor; the agent never uses this.
#[tauri::command]
pub async fn write_file(
    state: State<'_, AppState>,
    path: String,
    contents: String,
) -> Result<(), String> {
    let ws = state.workspace()?;
    blocking(move || {
        files::write_file(ws.project.root(), &path, &contents).map_err(|e| err_chain(&e))
    })
    .await
}

/// Creates an empty file or folder (human action from the Explorer). Never overwrites.
#[tauri::command]
pub async fn fs_create(state: State<'_, AppState>, path: String, dir: bool) -> Result<(), String> {
    let ws = state.workspace()?;
    blocking(move || files::create_entry(ws.project.root(), &path, dir).map_err(|e| err_chain(&e)))
        .await
}

/// Renames or moves a file or folder inside the project. Never overwrites.
#[tauri::command]
pub async fn fs_rename(state: State<'_, AppState>, from: String, to: String) -> Result<(), String> {
    let ws = state.workspace()?;
    blocking(move || files::rename_entry(ws.project.root(), &from, &to).map_err(|e| err_chain(&e)))
        .await
}

/// Deletes a file or folder after the person confirmed.
#[tauri::command]
pub async fn fs_delete(state: State<'_, AppState>, path: String) -> Result<(), String> {
    let ws = state.workspace()?;
    blocking(move || files::delete_entry(ws.project.root(), &path).map_err(|e| err_chain(&e))).await
}

/// Makes the module in `path` the design top (`role` "design") or the simulation testbench top
/// ("testbench"), writes indie.toml and reopens the project. Returns the new project info.
#[tauri::command]
pub async fn set_top_module(
    state: State<'_, AppState>,
    path: String,
    role: String,
    module: Option<String>,
) -> Result<ProjectInfo, String> {
    let ws = state.workspace()?;
    let root = ws.project.root().to_path_buf();
    {
        let root = root.clone();
        blocking(move || {
            files::set_top(&root, &path, &role, module.as_deref())
                .map(|_| ())
                .map_err(|e| err_chain(&e))
        })
        .await?;
    }
    open_project(state, root.to_string_lossy().into_owned()).await
}

/// The top modules in indie.toml that the sources no longer declare, with the modules they do
/// declare (the Explorer offers them). Reads the files again, so a renamed module shows up.
#[tauri::command]
pub async fn missing_tops(
    state: State<'_, AppState>,
) -> Result<Vec<indie_core::tops::MissingTop>, String> {
    let ws = state.workspace()?;
    blocking(move || Ok(ws.missing_tops())).await
}

/// Runs the core operation and returns what the UI needs. Pure of Tauri so it can be
/// tested: `emit` receives every streamed event.
pub fn execute_run(
    ws: &Workspace,
    runs: &ActiveRuns,
    run_id: &str,
    op: &str,
    emit: &(dyn Fn(RunEventPayload) + Sync),
) -> RunFinishedPayload {
    let outcome = Op::parse(op)
        .and_then(|op| {
            let cancel = runs.start(run_id)?;
            let sink = |event: &Event| {
                emit(RunEventPayload {
                    run_id: run_id.to_string(),
                    event: event.clone(),
                })
            };
            let result = op.run(ws, cancel, &sink);
            runs.finish(run_id);
            result
        })
        .map_err(|e| err_chain(&e));
    match outcome {
        Ok(record) => RunFinishedPayload {
            run_id: run_id.to_string(),
            record: Some(record),
            error: None,
        },
        Err(error) => RunFinishedPayload {
            run_id: run_id.to_string(),
            record: None,
            error: Some(error),
        },
    }
}

/// Starts `op` (`lint`, `sim` or `synth`) on a background thread. `run_id` is chosen by
/// the UI so it can cancel before this returns. Streamed events arrive as
/// [`RUN_EVENT`]; the final result is emitted as [`RUN_FINISHED`] and the `RunRecord` is
/// returned (an `Err` means the operation could not run at all).
#[tauri::command]
pub async fn run_op(
    app: AppHandle,
    state: State<'_, AppState>,
    op: String,
    run_id: String,
) -> Result<RunRecord, String> {
    let ws = state.workspace()?;
    let worker_app = app.clone();
    let finished = blocking(move || {
        // `State` can't move into the worker, so look the managed state up again.
        let state = worker_app.state::<AppState>();
        let emit_app = worker_app.clone();
        let emit = move |payload: RunEventPayload| {
            let _ = emit_app.emit(RUN_EVENT, payload);
        };
        Ok(execute_run(&ws, &state.runs, &run_id, &op, &emit))
    })
    .await?;
    let _ = app.emit(RUN_FINISHED, finished.clone());
    match finished {
        RunFinishedPayload {
            record: Some(record),
            ..
        } => Ok(record),
        RunFinishedPayload { error, .. } => Err(error.unwrap_or_else(|| "run failed".into())),
    }
}

/// Cancels a running operation; its whole process tree is killed. Returns false when the
/// run already finished.
#[tauri::command]
pub fn cancel_op(state: State<'_, AppState>, run_id: String) -> bool {
    state.runs.cancel(&run_id)
}

/// Probes backends and tools. Uses the open project's `[backends]` preferences when a
/// project is open.
#[tauri::command]
pub async fn doctor(state: State<'_, AppState>) -> Result<DoctorReport, String> {
    let ws = state.workspace().ok();
    blocking(move || {
        Ok(match ws {
            Some(ws) => doctor::run(&ws.toolchain),
            None => doctor::run(&Toolchain::detect(Default::default())),
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use indie_core::Project;
    use indie_exec::NativeBackend;

    use super::*;

    fn counter_workspace(dir: &Path, toolchain: Toolchain) -> Workspace {
        indie_project::templates::create(dir, "demo", "counter").unwrap();
        Workspace::with_toolchain(Project::load(dir).unwrap(), toolchain)
    }

    fn empty_toolchain() -> Toolchain {
        Toolchain::new(
            Arc::new(NativeBackend::with_search_dirs(vec![])),
            None,
            Default::default(),
        )
    }

    #[test]
    fn runs_that_cannot_start_report_an_error_and_free_the_run_id() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = counter_workspace(&tmp.path().join("p"), empty_toolchain());
        let runs = ActiveRuns::default();
        let emit = |_: RunEventPayload| {};

        let missing_tool = execute_run(&ws, &runs, "r1", "sim", &emit);
        assert!(missing_tool.record.is_none());
        assert!(missing_tool.error.unwrap().contains("iverilog not found"));
        // The id is free again, so the UI can retry with it.
        assert!(runs.start("r1").is_ok());
        runs.finish("r1");

        let bogus = execute_run(&ws, &runs, "r2", "rm -rf", &emit);
        assert!(bogus.error.unwrap().contains("unknown operation"));
        let bad_id = execute_run(&ws, &runs, "bad id", "sim", &emit);
        assert!(bad_id.error.unwrap().contains("invalid run id"));
    }

    #[test]
    #[ignore = "needs iverilog + vvp"]
    fn sim_streams_tagged_events_and_returns_the_record() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = counter_workspace(&tmp.path().join("p"), Toolchain::detect(Default::default()));
        let runs = ActiveRuns::default();
        let events = Mutex::new(Vec::new());
        let emit = |p: RunEventPayload| events.lock().unwrap().push(p);

        let done = execute_run(&ws, &runs, "run-a", "sim", &emit);
        let record = done.record.expect("sim should run");
        assert!(record.ok, "{}", record.summary);
        let events = events.into_inner().unwrap();
        assert!(events.iter().all(|e| e.run_id == "run-a"));
        assert!(matches!(events[0].event, Event::RunStarted { .. }));
        assert!(events.iter().any(|e| matches!(
            &e.event,
            Event::Line { text, .. } if text.contains("PASS")
        )));
    }

    /// Acceptance: cancelling stops a long simulation (`#100000000000` delay added to a
    /// scratch copy of the counter testbench).
    #[test]
    #[ignore = "needs iverilog + vvp"]
    fn cancel_stops_a_long_simulation() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        let ws = counter_workspace(&dir, Toolchain::detect(Default::default()));
        let tb = dir.join("tb/tb_counter.v");
        let text = std::fs::read_to_string(&tb).unwrap();
        std::fs::write(
            &tb,
            text.replace("$dumpvars(0, tb_counter);", "#100000000000;"),
        )
        .unwrap();

        let runs = ActiveRuns::default();
        let vvp_started = AtomicBool::new(false);
        let emit = |p: RunEventPayload| {
            if matches!(&p.event, Event::Command { tool, .. } if tool == "vvp") {
                vvp_started.store(true, Ordering::SeqCst);
            }
        };

        let started = Instant::now();
        let done = std::thread::scope(|s| {
            let worker = s.spawn(|| execute_run(&ws, &runs, "run-long", "sim", &emit));
            let deadline = Instant::now() + Duration::from_secs(60);
            while !vvp_started.load(Ordering::SeqCst) {
                assert!(Instant::now() < deadline, "vvp never started");
                std::thread::sleep(Duration::from_millis(20));
            }
            std::thread::sleep(Duration::from_millis(500));
            assert!(runs.cancel("run-long"));
            worker.join().unwrap()
        });
        let record = done
            .record
            .expect("a cancelled run still returns its record");
        assert!(!record.ok);
        assert!(record.commands.iter().any(|c| c.cancelled), "{record:?}");
        assert!(started.elapsed() < Duration::from_secs(30));
    }
}
