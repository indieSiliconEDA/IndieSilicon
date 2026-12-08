//! Backend of the layout cross-probe feature (task 8C). A thin wrapper over `indie_layout`
//! (ADR-016 bridge, rule 3): one KLayout session for the project, driven by a click on a DRC
//! marker or a timing path, selection events back, and run thumbnails. The CLI equivalents are
//! `indie layout open --rdb --marker` and `indie layout boxes`.
//!
//! KLayout is started by `indie_layout::KLayout::launch`, which kills the whole process tree
//! when the session is dropped (rule 6). `layout_cancel` aborts a start in progress;
//! `LayoutState::close` runs when the window is destroyed.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::Duration;

use indie_core::Workspace;
use indie_flow::rundir;
use indie_layout::instances::{self, InstanceIndex, NamedBox};
use indie_layout::protocol::Rect;
use indie_layout::{
    CancelToken, KLayout, LaunchOptions, Launcher, Opened, Polled, Probe, RunFiles, Shown, Status,
};
use indie_pdk::Catalog;
use indie_project::Project;
use serde::Serialize;

struct Inner {
    probe: Mutex<Probe>,
    /// Cancels a KLayout start in progress; replaced after every cancel.
    cancel: Arc<Mutex<CancelToken>>,
}

/// Shared state of the layout commands. Cloning shares it.
#[derive(Clone)]
pub struct LayoutState(Arc<Inner>);

impl Default for LayoutState {
    fn default() -> Self {
        let cancel = Arc::new(Mutex::new(CancelToken::new()));
        let token = cancel.clone();
        Self::with_launcher(
            Box::new(move |gds, lyp| {
                let opts = LaunchOptions {
                    cancel: token.lock().unwrap_or_else(|e| e.into_inner()).clone(),
                    ..LaunchOptions::default()
                };
                KLayout::locate()?.launch(Some(gds), lyp, &opts)
            }),
            cancel,
        )
    }
}

impl LayoutState {
    /// Tests give a launcher that connects to a fake bridge.
    pub fn with_launcher(launcher: Launcher, cancel: Arc<Mutex<CancelToken>>) -> Self {
        LayoutState(Arc::new(Inner {
            probe: Mutex::new(Probe::new(launcher)),
            cancel,
        }))
    }

    /// Quits KLayout (its process tree is killed if it does not leave).
    pub fn close(&self) {
        self.0
            .probe
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .close();
    }

    pub fn cancel(&self) {
        let mut t = self.0.cancel.lock().unwrap_or_else(|e| e.into_inner());
        t.cancel();
        *t = CancelToken::new();
    }

    fn probe(&self) -> std::sync::MutexGuard<'_, Probe> {
        self.0.probe.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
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

// ---- the run to show ------------------------------------------------------------------

struct Target {
    project: PathBuf,
    files: RunFiles,
    lyp: Option<PathBuf>,
    /// Why there is no `.lyp`, for the page.
    lyp_note: Option<String>,
}

/// `runs/flow/<name>` for the name in `runs/flow/latest` (as `indie signoff` does).
fn latest_run(project: &Project) -> Result<PathBuf, String> {
    let base = project.runs_dir().join(rundir::OP);
    let name = std::fs::read_to_string(base.join("latest"))
        .map_err(|_| "there is no flow run yet; run the flow first")?;
    Ok(base.join(name.trim()))
}

/// The KLayout layer properties of the project's PDK, from the Docker PDK store on this host.
/// A PDK that lives inside WSL or a native Linux home is not reachable here: no `.lyp`.
fn layer_props(project: &Project) -> (Option<PathBuf>, Option<String>) {
    let Some(pdk) = &project.manifest.pdk else {
        return (None, Some("indie.toml has no [pdk] section".into()));
    };
    let Ok(pdk) = Catalog::embedded().find(&pdk.name) else {
        return (None, Some(format!("unknown PDK {}", pdk.name)));
    };
    let found = indie_pdk::host::docker_store_dir()
        .and_then(|store| pdk.layer_props(&store.join(&pdk.dir)))
        .or_else(|| wsl_layer_props(project, pdk));
    let note = found.is_none().then(|| {
        format!(
            "no KLayout layer properties for {} on this machine; KLayout uses default colours",
            pdk.name
        )
    });
    (found, note)
}

/// The PDK's layer file as Windows sees it (`\\wsl.localhost\<distro>\...`) when the PDK is
/// installed in a WSL distro. Asking the distro takes a moment, so a found file is remembered.
fn wsl_layer_props(project: &Project, pdk: &indie_pdk::Pdk) -> Option<PathBuf> {
    // Unit tests drive a fake KLayout: they must not reach a real distro on the machine.
    if cfg!(test) {
        return None;
    }
    static FOUND: Mutex<std::collections::BTreeMap<String, PathBuf>> =
        Mutex::new(std::collections::BTreeMap::new());
    let mut found = FOUND.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = found.get(&pdk.name) {
        return Some(p.clone());
    }
    let options = indie_pdk::OpenOptions {
        backend: None,
        docker_dir: None,
    };
    let manager =
        indie_pdk::PdkManager::open(&indie_core::toolchain_for(project), &options).ok()?;
    let distro = manager.backend_label().strip_prefix("wsl:")?.to_string();
    let dir = manager
        .paths(&pdk.name, None, &indie_core::CancelToken::new())
        .ok()?
        .dir;
    // ciel installs the PDK folder as a symlink, which Windows cannot follow through
    // \\wsl.localhost: take its real path from the distro.
    let mut readlink = std::process::Command::new("wsl.exe");
    readlink.args(["-d", &distro, "-e", "readlink", "-f", "--", &dir]);
    let out = indie_exec::process::run_command(
        readlink,
        Some(Duration::from_secs(20)),
        &indie_core::CancelToken::new(),
        &|_, _| {},
        &|_| true,
    )
    .ok()?;
    let real = out.stdout.trim();
    let dir = if out.success() && real.starts_with('/') {
        real.to_string()
    } else {
        dir
    };
    let unc = indie_exec::wsl::wsl_to_windows(&dir, Some(&distro))?;
    let lyp = pdk.layer_props(Path::new(&unc))?;
    found.insert(pdk.name.clone(), lyp.clone());
    Some(lyp)
}

fn target(root: &str, run_dir: Option<&str>) -> Result<Target, String> {
    let project = Project::discover(Path::new(root)).map_err(err)?;
    let dir = match run_dir.filter(|d| !d.trim().is_empty()) {
        Some(d) => PathBuf::from(d),
        None => latest_run(&project)?,
    };
    let files = RunFiles::find(&dir).map_err(err)?;
    let (lyp, lyp_note) = layer_props(&project);
    Ok(Target {
        project: project.root().to_path_buf(),
        files,
        lyp,
        lyp_note,
    })
}

// ---- commands (plain functions, so tests call them with a fake bridge) -------------------

#[derive(Debug, Serialize)]
pub struct OpenPayload {
    pub opened: Opened,
    pub run_dir: PathBuf,
    pub lyp: Option<PathBuf>,
    pub lyp_note: Option<String>,
    /// The run has a KLayout marker database (otherwise DRC clicks highlight the box only).
    pub has_markers: bool,
}

fn open_target(state: &LayoutState, t: &Target) -> Result<Opened, String> {
    state
        .probe()
        .open(&t.project, t.files.clone(), t.lyp.clone())
        .map_err(err)
}

pub fn open(state: &LayoutState, root: &str, run_dir: Option<&str>) -> Result<OpenPayload, String> {
    let t = target(root, run_dir)?;
    let opened = open_target(state, &t)?;
    Ok(OpenPayload {
        opened,
        run_dir: t.files.run_dir.clone(),
        has_markers: t.files.lyrdb.is_some(),
        lyp: t.lyp,
        lyp_note: t.lyp_note,
    })
}

/// DRC "Show in layout": opens the run (a no-op when it is shown), then zooms to the marker.
pub fn show_drc(
    state: &LayoutState,
    root: &str,
    run_dir: Option<&str>,
    rule: &str,
    area: Rect,
) -> Result<Shown, String> {
    let t = target(root, run_dir)?;
    open_target(state, &t)?;
    state.probe().show_drc(rule, area).map_err(err)
}

#[derive(Debug, Serialize)]
pub struct PathShown {
    pub shown: Shown,
    pub boxes: Vec<NamedBox>,
    /// Pins that are not instances (ports) or that the database does not know.
    pub missing: Vec<String>,
}

fn instance_table(
    root: &str,
    files: &RunFiles,
    cancel: &CancelToken,
) -> Result<InstanceIndex, String> {
    if let Some(idx) = instances::load_cached(files) {
        return Ok(idx);
    }
    let ws = Workspace::open(Path::new(root)).map_err(|e| err_chain(&e))?;
    let tool = ws.toolchain.resolve("openroad").map_err(err)?;
    instances::load_or_build(&tool, files, cancel).map_err(err)
}

/// Timing "Show path in layout": stage pins -> cell boxes (ODB through `openroad` batch,
/// cached in the run) -> highlight and zoom.
pub fn show_path(
    state: &LayoutState,
    root: &str,
    run_dir: Option<&str>,
    pins: &[String],
) -> Result<PathShown, String> {
    let t = target(root, run_dir)?;
    let cancel = state
        .0
        .cancel
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let idx = instance_table(root, &t.files, &cancel)?;
    let (boxes, missing) = idx.boxes_for(pins);
    if boxes.is_empty() {
        return Err(format!(
            "none of the path's pins is a placed cell ({} ports or unknown names)",
            missing.len()
        ));
    }
    open_target(state, &t)?;
    let mut probe = state.probe();
    probe.set_instances(Arc::new(idx));
    let rects: Vec<Rect> = boxes.iter().map(|b| b.bbox).collect();
    let shown = probe.show_boxes(&rects).map_err(err)?;
    Ok(PathShown {
        shown,
        boxes,
        missing,
    })
}

/// Selection events. Never waits for a busy session (a start takes seconds): returns nothing.
pub fn events(state: &LayoutState) -> Result<Polled, String> {
    let mut probe = match state.0.probe.try_lock() {
        Ok(p) => p,
        Err(TryLockError::Poisoned(e)) => e.into_inner(),
        Err(TryLockError::WouldBlock) => return Ok(Polled::default()),
    };
    probe.poll(Duration::from_millis(40)).map_err(err)
}

pub fn status(state: &LayoutState) -> Status {
    match state.0.probe.try_lock() {
        Ok(p) => p.status(),
        Err(TryLockError::Poisoned(e)) => e.into_inner().status(),
        Err(TryLockError::WouldBlock) => Status {
            open: true,
            run_dir: None,
            gds: None,
            has_lyp: false,
            has_instances: false,
        },
    }
}

/// The PNG of a run for the history: LibreLane's render, else a batch render (no window).
pub fn thumbnail(state: &LayoutState, root: &str, run_dir: &str) -> Result<Vec<u8>, String> {
    let t = target(root, Some(run_dir))?;
    let cancel = state
        .0
        .cancel
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let png = t
        .files
        .thumbnail(KLayout::locate, t.lyp.as_deref(), &cancel)
        .map_err(err)?;
    std::fs::read(&png).map_err(|e| format!("reading {}: {e}", png.display()))
}

/// Pixels of the viewer's render: sharp at a few times the fitted size, a few MB of PNG.
pub const VIEW_SIZE: u32 = 4096;

pub fn view(state: &LayoutState, root: &str, run_dir: &str) -> Result<Vec<u8>, String> {
    let t = target(root, Some(run_dir))?;
    let cancel = state
        .0
        .cancel
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let png = t
        .files
        .view(KLayout::locate, t.lyp.as_deref(), VIEW_SIZE, &cancel)
        .map_err(err)?;
    std::fs::read(&png).map_err(|e| format!("reading {}: {e}", png.display()))
}

// ---- Tauri commands -------------------------------------------------------------------------

/// Shows a flow run in KLayout (empty `run_dir` = the latest run). Reuses a running KLayout.
#[tauri::command]
pub async fn layout_open(
    state: tauri::State<'_, LayoutState>,
    root: String,
    run_dir: Option<String>,
) -> Result<OpenPayload, String> {
    let state = state.inner().clone();
    blocking(move || open(&state, &root, run_dir.as_deref())).await
}

#[tauri::command]
pub async fn layout_show_drc(
    state: tauri::State<'_, LayoutState>,
    root: String,
    run_dir: Option<String>,
    rule: String,
    area: Rect,
) -> Result<Shown, String> {
    let state = state.inner().clone();
    blocking(move || show_drc(&state, &root, run_dir.as_deref(), &rule, area)).await
}

#[tauri::command]
pub async fn layout_show_path(
    state: tauri::State<'_, LayoutState>,
    root: String,
    run_dir: Option<String>,
    pins: Vec<String>,
) -> Result<PathShown, String> {
    let state = state.inner().clone();
    blocking(move || show_path(&state, &root, run_dir.as_deref(), &pins)).await
}

#[tauri::command]
pub async fn layout_events(state: tauri::State<'_, LayoutState>) -> Result<Polled, String> {
    let state = state.inner().clone();
    blocking(move || events(&state)).await
}

#[tauri::command]
pub async fn layout_status(state: tauri::State<'_, LayoutState>) -> Result<Status, String> {
    Ok(status(state.inner()))
}

/// Aborts a KLayout start or a thumbnail render in progress.
#[tauri::command]
pub async fn layout_cancel(state: tauri::State<'_, LayoutState>) -> Result<(), String> {
    state.cancel();
    Ok(())
}

#[tauri::command]
pub async fn layout_close(state: tauri::State<'_, LayoutState>) -> Result<(), String> {
    let state = state.inner().clone();
    blocking(move || {
        state.close();
        Ok(())
    })
    .await
}

/// PNG bytes of a run's layout (raw IPC response: the page shows it through a blob URL).
#[tauri::command]
pub async fn layout_thumbnail(
    state: tauri::State<'_, LayoutState>,
    root: String,
    run_dir: String,
) -> Result<tauri::ipc::Response, String> {
    let state = state.inner().clone();
    blocking(move || thumbnail(&state, &root, &run_dir))
        .await
        .map(tauri::ipc::Response::new)
}

/// PNG bytes of a run's layout at [`VIEW_SIZE`], for the in-app layout viewer.
#[tauri::command]
pub async fn layout_view(
    state: tauri::State<'_, LayoutState>,
    root: String,
    run_dir: String,
) -> Result<tauri::ipc::Response, String> {
    let state = state.inner().clone();
    blocking(move || view(&state, &root, &run_dir))
        .await
        .map(tauri::ipc::Response::new)
}

#[cfg(test)]
mod tests;
