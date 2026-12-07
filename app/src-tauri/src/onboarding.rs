//! Backend of the first-run wizard (`app/src/features/onboarding`), the diagnostics button and
//! the updater. Thin: the work is in `indie-setup` (tools, engine), `indie-pdk` and
//! `indie-core` (doctor, diagnostics); the same operations are on the CLI (`indie setup`,
//! `indie engine`, `indie pdk`, `indie diagnostics`).
//!
//! - **State.** `onboarding.json` in the app config directory keeps which steps are done,
//!   skipped or failed and whether Windows still has to restart for WSL2, so the wizard resumes
//!   after a restart of the app or of Windows. It is validated on load; a bad file means a fresh
//!   wizard, never a crash.
//! - **System changes** (enabling WSL2, importing a distro, pulling an image) run through the
//!   `Runner` trait only after the user's click, and are tested with fakes (in `indie-setup`).
//! - **Cancel.** One step runs at a time; `onboarding_cancel` cancels it and its process tree.
//! - **Updater.** The updater plugin is only registered when `plugins.updater` exists in the
//!   merged Tauri config, which only the release workflow adds (it needs the public signing key).
//!   Development and unsigned builds report "not configured".

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use indie_core::CancelToken;
use indie_core::diagnostics::{self, Options, Redactor};
use indie_exec::runner::{Runner, SystemRunner};
use indie_pdk::{BackendKind, Catalog, OpenOptions, PdkClass, PdkEvent, PdkManager, PdkStatus};
use indie_setup::engine::{self, ChangeReport, EnableOutcome, Engine, Record, WslState};
use indie_setup::{DEFAULT_BUNDLE, InstallOptions, Installer, Progress};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};

use crate::settings::{blocking, config_dir, doctor_report};

pub const STATE_FILE: &str = "onboarding.json";
pub const STATE_VERSION: u32 = 1;
pub const PROGRESS_EVENT: &str = "onboarding://progress";
const STEPS: [&str; 7] = ["check", "tools", "wsl", "engine", "pdk", "project", "done"];
const STATUSES: [&str; 3] = ["done", "skipped", "failed"];
const MAX_MESSAGE: usize = 400;

// ------------------------------------------------------------------------------- state

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepRecord {
    /// `done`, `skipped` or `failed`.
    pub status: String,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WizardState {
    pub version: u32,
    /// The wizard was finished or dismissed; it does not open by itself again.
    pub completed: bool,
    pub steps: BTreeMap<String, StepRecord>,
    /// WSL2 was enabled and Windows has not restarted yet (as far as the wizard knows).
    pub wsl_reboot_pending: bool,
}

impl Default for WizardState {
    fn default() -> Self {
        Self {
            version: STATE_VERSION,
            completed: false,
            steps: BTreeMap::new(),
            wsl_reboot_pending: false,
        }
    }
}

impl WizardState {
    pub fn validate(&self) -> Result<(), String> {
        for (id, rec) in &self.steps {
            if !STEPS.contains(&id.as_str()) {
                return Err(format!("unknown step '{id}'"));
            }
            if !STATUSES.contains(&rec.status.as_str()) {
                return Err(format!("step '{id}': bad status '{}'", rec.status));
            }
            if rec.message.as_ref().is_some_and(|m| m.len() > MAX_MESSAGE) {
                return Err(format!("step '{id}': message too long"));
            }
        }
        Ok(())
    }
}

fn state_file(dir: &Path) -> PathBuf {
    dir.join(STATE_FILE)
}

pub fn load_state(dir: &Path) -> WizardState {
    std::fs::read_to_string(state_file(dir))
        .ok()
        .and_then(|t| serde_json::from_str::<WizardState>(&t).ok())
        .filter(|s| s.version == STATE_VERSION && s.validate().is_ok())
        .unwrap_or_default()
}

/// Atomic: temp file in the same directory, then rename.
pub fn save_state(dir: &Path, state: &WizardState) -> Result<(), String> {
    state.validate()?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let tmp = dir.join(format!("{STATE_FILE}.tmp"));
    let json = serde_json::to_string_pretty(state).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, json + "\n")
        .map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, state_file(dir))
        .map_err(|e| format!("cannot write {}: {e}", state_file(dir).display()))
}

#[tauri::command]
pub async fn onboarding_state_load(app: AppHandle) -> Result<WizardState, String> {
    let dir = config_dir(&app)?;
    blocking(move || Ok(load_state(&dir))).await
}

#[tauri::command]
pub async fn onboarding_state_save(
    app: AppHandle,
    state: WizardState,
) -> Result<WizardState, String> {
    let dir = config_dir(&app)?;
    blocking(move || {
        save_state(&dir, &state)?;
        Ok(state)
    })
    .await
}

// ------------------------------------------------------------------------------- detect

/// What the check step shows.
#[derive(Debug, Serialize)]
pub struct Detect {
    pub os: String,
    pub arch: String,
    pub doctor: indie_core::doctor::DoctorReport,
    pub tools_dir: String,
    /// `indie setup --status` for the OSS CAD Suite; `None` when the tools directory is unknown.
    pub tools: Option<indie_setup::Status>,
    pub wsl: WslState,
    pub wsl_distros: Vec<String>,
    /// Docker server version, when the daemon answers.
    pub docker: Option<String>,
    pub engine: Record,
}

/// The parts of detection that call host programs (so they can be tested with a fake).
pub struct SystemFacts {
    pub wsl: WslState,
    pub wsl_distros: Vec<String>,
    pub docker: Option<String>,
}

pub fn system_facts(runner: &dyn Runner, os: &str) -> SystemFacts {
    let wsl = engine::wsl_state(runner, os);
    let wsl_distros = if wsl == WslState::Ready {
        engine::wsl_distros(runner)
    } else {
        Vec::new()
    };
    let args = [
        "version".to_string(),
        "--format".into(),
        "{{.Server.Version}}".into(),
    ];
    let docker = runner
        .run(
            "docker",
            &args,
            std::time::Duration::from_secs(12),
            &CancelToken::new(),
        )
        .ok()
        .filter(|o| o.success())
        .map(|o| o.stdout.trim().to_string())
        .filter(|v| !v.is_empty());
    SystemFacts {
        wsl,
        wsl_distros,
        docker,
    }
}

fn tools_dir() -> Result<PathBuf, String> {
    indie_exec::native::default_tools_dir()
        .ok_or_else(|| "no tools directory: set INDIE_TOOLS_DIR".to_string())
}

#[tauri::command]
pub async fn onboarding_detect(root: Option<String>) -> Result<Detect, String> {
    blocking(move || {
        let facts = system_facts(&SystemRunner, std::env::consts::OS);
        let dir = tools_dir().ok();
        let tools = dir
            .as_ref()
            .and_then(|d| Installer::new(d.clone()).status(DEFAULT_BUNDLE).ok());
        Ok(Detect {
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            doctor: doctor_report(root.as_deref().map(Path::new)),
            tools_dir: dir
                .as_ref()
                .map(|d| d.display().to_string())
                .unwrap_or_default(),
            tools,
            wsl: facts.wsl,
            wsl_distros: facts.wsl_distros,
            docker: facts.docker,
            engine: dir.map(|d| engine::load_record(&d)).unwrap_or_default(),
        })
    })
    .await
}

// ------------------------------------------------------------------------------ running

#[derive(Default)]
pub struct OnboardingState {
    cancel: Mutex<Option<CancelToken>>,
}

impl OnboardingState {
    /// Starts a step: `Err` when another one is running.
    fn begin(&self) -> Result<CancelToken, String> {
        let mut g = self.cancel.lock().unwrap_or_else(|e| e.into_inner());
        if g.is_some() {
            return Err("another setup step is still running".into());
        }
        let t = CancelToken::new();
        *g = Some(t.clone());
        Ok(t)
    }

    fn end(&self) {
        *self.cancel.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

#[tauri::command]
pub fn onboarding_cancel(state: State<'_, OnboardingState>) {
    if let Some(t) = state
        .cancel
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
    {
        t.cancel();
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ProgressPayload {
    pub step: String,
    pub text: String,
    pub done: Option<u64>,
    pub total: Option<u64>,
}

fn emit(
    app: &AppHandle,
    step: &str,
    text: impl Into<String>,
    done: Option<u64>,
    total: Option<u64>,
) {
    let _ = app.emit(
        PROGRESS_EVENT,
        ProgressPayload {
            step: step.into(),
            text: text.into(),
            done,
            total,
        },
    );
}

/// Runs `f` as the one active step on a plain thread (the setup HTTP client panics inside an
/// async task), and frees the slot afterwards.
async fn step<T, F>(state: &State<'_, OnboardingState>, f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(CancelToken) -> Result<T, String> + Send + 'static,
{
    let cancel = state.begin()?;
    let out = blocking(move || f(cancel)).await;
    state.end();
    out
}

#[tauri::command]
pub async fn onboarding_tools_install(
    app: AppHandle,
    state: State<'_, OnboardingState>,
) -> Result<serde_json::Value, String> {
    step(&state, move |cancel| {
        let installer = Installer::with_default_dir().map_err(|e| e.to_string())?;
        let mut last = 0u8;
        let report = installer
            .install(
                DEFAULT_BUNDLE,
                &InstallOptions::default(),
                &mut |p| {
                    let (text, done, total) = match p {
                        Progress::Downloading { done, total } => ("Downloading", done, total),
                        Progress::Verifying { done, total } => {
                            ("Checking the download", done, Some(total))
                        }
                        Progress::Extracting { done, total } => ("Unpacking", done, Some(total)),
                        Progress::Activating => ("Switching to the new version", 0, None),
                    };
                    // About 100 events per phase are plenty for a progress bar.
                    let pct = total
                        .filter(|t| *t > 0)
                        .map(|t| (done * 100 / t) as u8)
                        .unwrap_or(0);
                    if pct != last || total.is_none() {
                        last = pct;
                        emit(&app, "tools", text, Some(done), total);
                    }
                },
                &|| cancel.is_cancelled(),
            )
            .map_err(|e| e.to_string())?;
        serde_json::to_value(report).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn onboarding_wsl_enable(
    state: State<'_, OnboardingState>,
) -> Result<EnableOutcome, String> {
    step(&state, |cancel| {
        engine::wsl_enable(&SystemRunner, &cancel).map_err(|e| e.0)
    })
    .await
}

#[tauri::command]
pub async fn onboarding_engine_import(
    app: AppHandle,
    state: State<'_, OnboardingState>,
    rootfs: String,
    version: String,
) -> Result<ChangeReport, String> {
    step(&state, move |cancel| {
        emit(
            &app,
            "engine",
            "Importing the engine into WSL2 (a few minutes)",
            None,
            None,
        );
        engine::import_wsl(
            &SystemRunner,
            &tools_dir()?,
            Path::new(&rootfs),
            &version,
            &cancel,
        )
        .map_err(|e| e.0)
    })
    .await
}

#[tauri::command]
pub async fn onboarding_engine_pull(
    app: AppHandle,
    state: State<'_, OnboardingState>,
    image: String,
) -> Result<ChangeReport, String> {
    step(&state, move |cancel| {
        emit(
            &app,
            "engine",
            "Pulling the engine image (several GB)",
            None,
            None,
        );
        engine::pull_docker(&SystemRunner, &tools_dir()?, &image, &cancel).map_err(|e| e.0)
    })
    .await
}

#[tauri::command]
pub async fn onboarding_engine_rollback() -> Result<Engine, String> {
    blocking(|| engine::rollback(&SystemRunner, &tools_dir()?).map_err(|e| e.0)).await
}

// ---------------------------------------------------------------- set up everything

/// A fixed drive the engine and PDKs can go on.
#[derive(Debug, Serialize)]
pub struct Drive {
    pub path: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
}

/// Local, non-removable drives, most free space first.
#[tauri::command]
pub fn onboarding_drives() -> Vec<Drive> {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mut out: Vec<Drive> = disks
        .list()
        .iter()
        .filter(|d| !d.is_removable() && d.total_space() > 0)
        .map(|d| Drive {
            path: d.mount_point().to_string_lossy().into_owned(),
            free_bytes: d.available_space(),
            total_bytes: d.total_space(),
        })
        .collect();
    out.sort_by_key(|d| std::cmp::Reverse(d.free_bytes));
    out.dedup_by(|a, b| a.path == b.path);
    out
}

/// Where the one-click setup puts the engine: `<drive>\IndieSilicon`, or the tools folder.
fn install_root(drive: Option<&str>) -> Result<PathBuf, String> {
    match drive.map(str::trim).filter(|d| !d.is_empty()) {
        None => tools_dir(),
        Some(d) => {
            let root = Path::new(d);
            if !root.is_absolute()
                || !onboarding_drives()
                    .iter()
                    .any(|x| Path::new(&x.path) == root)
            {
                return Err(format!("{d} is not a local drive"));
            }
            Ok(root.join("IndieSilicon"))
        }
    }
}

#[derive(Debug, Serialize)]
pub struct EverythingReport {
    pub engine: String,
    pub pdks: Vec<String>,
}

/// One click: downloads the pinned engine (if it is not the current one yet), imports it as
/// IndieSilicon's own WSL distro, makes it the distro every backend uses, then installs every Fab
/// PDK into it. Each part is checked against its sha256 before use. The user's own distros are
/// never touched.
#[tauri::command]
pub async fn onboarding_setup_everything(
    app: AppHandle,
    state: State<'_, OnboardingState>,
    drive: Option<String>,
    pdks: Vec<String>,
) -> Result<EverythingReport, String> {
    let cfg = config_dir(&app)?;
    step(&state, move |cancel| {
        let lock = indie_setup::engine_release::pinned()
            .ok_or("this build has no engine release pinned yet")?;
        let offered = onboarding_pdk_list();
        if let Some(bad) = pdks.iter().find(|n| !offered.iter().any(|p| &p.name == *n)) {
            return Err(format!("'{bad}' is not a PDK the wizard installs"));
        }
        let tools = tools_dir()?;
        let root = install_root(drive.as_deref())?;
        let current = engine::load_record(&tools).current;
        let engine_name = match current.filter(|e| e.version == lock.version) {
            Some(e) => e.name,
            None => {
                let dl = root.join("downloads");
                let mut last = 0u8;
                let archive = indie_setup::engine_release::fetch(
                    &lock,
                    &dl,
                    &Default::default(),
                    &mut |p| {
                        use indie_setup::engine_release::FetchProgress as F;
                        let (text, done, total) = match p {
                            F::Downloading { done, total } => {
                                ("Downloading the engine", done, total)
                            }
                            F::Checking { done, total } => {
                                ("Checking the engine download", done, total)
                            }
                        };
                        let pct = (done * 100 / total.max(1)) as u8;
                        if pct != last {
                            last = pct;
                            emit(&app, "everything", text, Some(done), Some(total));
                        }
                    },
                    &|| cancel.is_cancelled(),
                )
                .map_err(|e| e.to_string())?;
                emit(
                    &app,
                    "everything",
                    "Installing the engine into WSL2 (a few minutes)",
                    None,
                    None,
                );
                let report = engine::import_wsl_at(
                    &SystemRunner,
                    &tools,
                    &root,
                    &archive,
                    &lock.version,
                    &cancel,
                )
                .map_err(|e| e.0)?;
                let _ = std::fs::remove_file(&archive);
                report.engine.name
            }
        };
        // Every backend (flows, PDKs, terminal) now uses the engine.
        let (mut settings, _) = crate::settings::load_from(&cfg);
        settings.wsl_distro = engine_name.clone();
        let settings = crate::settings::save_to(&cfg, settings)?;
        crate::settings::apply_env(&settings);

        let toolchain = indie_exec::Toolchain::detect(Default::default());
        let m = PdkManager::open(
            &toolchain,
            &OpenOptions {
                backend: Some(BackendKind::Wsl),
                docker_dir: None,
            },
        )
        .map_err(|e| e.to_string())?;
        let opts = indie_pdk::InstallOptions {
            lean: true,
            ..Default::default()
        };
        let mut done = Vec::new();
        for p in offered.into_iter().filter(|p| pdks.contains(&p.name)) {
            if cancel.is_cancelled() {
                return Err("cancelled".into());
            }
            emit(
                &app,
                "everything",
                format!("Installing the {} PDK", p.title),
                None,
                None,
            );
            if p.installed != Some(true) {
                m.install(&p.name, &opts, &cancel, &|e: &PdkEvent| match e {
                    PdkEvent::Step { title } => emit(&app, "everything", title.clone(), None, None),
                    PdkEvent::Line { text, .. } => {
                        emit(&app, "everything", text.clone(), None, None)
                    }
                })
                .map_err(|e| format!("{}: {e}", p.title))?;
            }
            done.push(p.name);
        }
        Ok(EverythingReport {
            engine: engine_name,
            pdks: done,
        })
    })
    .await
}

// ---------------------------------------------------------------------------------- PDKs

/// The Fab PDKs the wizard offers. Learning PDKs are not listed here: they need no wizard step
/// and are never presented as manufacturable (CLAUDE.md rule 5).
pub fn fab_pdks(all: Vec<PdkStatus>) -> Vec<PdkStatus> {
    all.into_iter()
        .filter(|p| matches!(p.class, PdkClass::Fab | PdkClass::FabExperimental))
        .collect()
}

#[tauri::command]
pub fn onboarding_pdk_list() -> Vec<PdkStatus> {
    fab_pdks(indie_pdk::manager::status_list(Catalog::embedded(), None))
}

#[tauri::command]
pub async fn onboarding_pdk_install(
    app: AppHandle,
    state: State<'_, OnboardingState>,
    name: String,
) -> Result<serde_json::Value, String> {
    step(&state, move |cancel| {
        if !onboarding_pdk_list().iter().any(|p| p.name == name) {
            return Err(format!("'{name}' is not a PDK the wizard installs"));
        }
        let toolchain = indie_exec::Toolchain::detect(Default::default());
        let m = PdkManager::open(
            &toolchain,
            &OpenOptions {
                backend: None::<BackendKind>,
                docker_dir: None,
            },
        )
        .map_err(|e| e.to_string())?;
        let opts = indie_pdk::InstallOptions {
            lean: true,
            ..Default::default()
        };
        let report = m
            .install(&name, &opts, &cancel, &|e: &PdkEvent| match e {
                PdkEvent::Step { title } => emit(&app, "pdk", title.clone(), None, None),
                PdkEvent::Line { text, .. } => emit(&app, "pdk", text.clone(), None, None),
            })
            .map_err(|e| e.to_string())?;
        serde_json::to_value(report).map_err(|e| e.to_string())
    })
    .await
}

// ------------------------------------------------------------------------- diagnostics

/// Writes the diagnostics zip into `<config>/diagnostics/` and returns where it is.
#[tauri::command]
pub async fn onboarding_diagnostics(
    app: AppHandle,
    include_sources: bool,
    project: Option<String>,
) -> Result<diagnostics::Summary, String> {
    let dir = config_dir(&app)?;
    blocking(move || {
        let out_dir = dir.join("diagnostics");
        std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
        let out = out_dir.join(format!(
            "indie-diagnostics-{}.zip",
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        ));
        let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap_or_default();
        let opts = Options {
            app_version: env!("CARGO_PKG_VERSION").into(),
            os: std::env::consts::OS.into(),
            logs_dir: None,
            project: project.map(PathBuf::from),
            include_sources,
            tools_dir: indie_exec::native::default_tools_dir(),
            extra: vec![
                ("onboarding.json".into(), read(STATE_FILE)),
                ("settings.json".into(), read(crate::settings::SETTINGS_FILE)),
            ],
        };
        let report = doctor_report(opts.project.as_deref());
        diagnostics::create(
            &opts,
            &SystemRunner,
            Some(&report),
            &Redactor::from_env(),
            &out,
        )
        .map_err(|e| e.to_string())
    })
    .await
}

// ---------------------------------------------------------------------------- updater

#[derive(Debug, Serialize)]
pub struct UpdateInfo {
    /// False in builds without `plugins.updater` (development, unsigned local builds).
    pub configured: bool,
    pub available: bool,
    pub version: Option<String>,
    pub notes: Option<String>,
}

/// True when the merged Tauri config has the updater section (the release workflow adds it).
pub fn updater_configured(app: &AppHandle) -> bool {
    app.config().plugins.0.contains_key("updater")
}

#[tauri::command]
pub async fn update_check(app: AppHandle) -> Result<UpdateInfo, String> {
    use tauri_plugin_updater::UpdaterExt;
    if !updater_configured(&app) {
        return Ok(UpdateInfo {
            configured: false,
            available: false,
            version: None,
            notes: None,
        });
    }
    let update = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| format!("could not check for updates: {e}"))?;
    Ok(UpdateInfo {
        configured: true,
        available: update.is_some(),
        version: update.as_ref().map(|u| u.version.clone()),
        notes: update.and_then(|u| u.body),
    })
}

/// Downloads the update (the signature is verified against the public key in the config) and
/// restarts. Settings, projects and the engine are not touched.
#[tauri::command]
pub async fn update_install(app: AppHandle) -> Result<(), String> {
    use tauri_plugin_updater::UpdaterExt;
    if !updater_configured(&app) {
        return Err("this build has no updater configured".into());
    }
    let update = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?
        .ok_or("already up to date")?;
    update
        .download_and_install(|_, _| {}, || {})
        .await
        .map_err(|e| format!("update failed: {e}"))?;
    app.restart()
}

#[cfg(test)]
mod tests {
    use indie_exec::runner::{Canned, FakeRunner};

    use super::*;

    #[test]
    fn state_round_trips_and_bad_files_mean_a_fresh_wizard() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load_state(dir.path()), WizardState::default());
        let mut s = WizardState::default();
        s.steps.insert(
            "wsl".into(),
            StepRecord {
                status: "done".into(),
                message: None,
            },
        );
        s.wsl_reboot_pending = true;
        save_state(dir.path(), &s).unwrap();
        assert_eq!(load_state(dir.path()), s);
        std::fs::write(state_file(dir.path()), "{ not json").unwrap();
        assert_eq!(load_state(dir.path()), WizardState::default());
        std::fs::write(
            state_file(dir.path()),
            r#"{"version":1,"completed":true,"steps":{"nope":{"status":"done","message":null}},"wsl_reboot_pending":false}"#,
        )
        .unwrap();
        assert_eq!(
            load_state(dir.path()),
            WizardState::default(),
            "unknown step id"
        );
    }

    #[test]
    fn save_rejects_bad_steps() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = WizardState::default();
        s.steps.insert(
            "tools".into(),
            StepRecord {
                status: "maybe".into(),
                message: None,
            },
        );
        assert!(save_state(dir.path(), &s).is_err());
        assert!(!state_file(dir.path()).exists());
    }

    #[test]
    fn only_one_step_runs_at_a_time() {
        let st = OnboardingState::default();
        let t = st.begin().unwrap();
        assert!(st.begin().is_err());
        assert!(!t.is_cancelled());
        st.end();
        assert!(st.begin().is_ok());
    }

    #[test]
    fn facts_come_from_the_runner_and_skip_wsl_off_windows() {
        let r = FakeRunner::new(vec![
            Canned {
                program: "wsl.exe",
                args_prefix: vec!["--status"],
                code: 0,
                stdout: "Default Version: 2",
            },
            Canned {
                program: "wsl.exe",
                args_prefix: vec!["-l"],
                code: 0,
                stdout: "Ubuntu\n",
            },
            Canned {
                program: "docker",
                args_prefix: vec!["version"],
                code: 0,
                stdout: "27.1.1\n",
            },
        ]);
        let f = system_facts(&r, "windows");
        assert_eq!(f.wsl, WslState::Ready);
        assert_eq!(f.wsl_distros, vec!["Ubuntu"]);
        assert_eq!(f.docker.as_deref(), Some("27.1.1"));
        let none = FakeRunner::new(vec![]);
        let f = system_facts(&none, "linux");
        assert_eq!(f.wsl, WslState::NotWindows);
        assert!(f.docker.is_none() && f.wsl_distros.is_empty());
        assert!(
            none.calls().iter().all(|c| c[0] != "wsl.exe"),
            "no wsl calls off Windows"
        );
    }

    #[test]
    fn the_wizard_offers_fab_pdks_only() {
        let list = onboarding_pdk_list();
        assert!(!list.is_empty());
        assert!(list.iter().all(|p| p.class != PdkClass::Learning));
        for learning in ["asap7", "nangate45", "gt2n", "osu025"] {
            assert!(list.iter().all(|p| p.name != learning));
        }
    }

    /// The Rust side writes `app/src/features/onboarding/fixtures/onboarding.json`; the vitest
    /// files parse it, so the TypeScript parsers cannot drift. Regenerate with
    /// `UPDATE_FIXTURES=1 cargo test -p indie-app onboarding_fixture`.
    #[test]
    fn onboarding_fixture_matches_the_types() {
        use indie_core::doctor::{BackendStatus, DoctorReport, ToolStatus};
        use indie_setup::engine::EngineKind;

        let mut state = WizardState::default();
        state.steps.insert(
            "check".into(),
            StepRecord {
                status: "done".into(),
                message: None,
            },
        );
        state.steps.insert(
            "wsl".into(),
            StepRecord {
                status: "failed".into(),
                message: Some("needs a restart".into()),
            },
        );
        state.wsl_reboot_pending = true;
        let engine = Engine {
            kind: EngineKind::Wsl,
            name: "indie-engine-2026.12.01-1".into(),
            version: "2026.12.01-1".into(),
            dir: Some("C:/Users/me/AppData/Local/indie/wsl/indie-engine-2026.12.01-1".into()),
        };
        let detect = Detect {
            os: "windows".into(),
            arch: "x86_64".into(),
            doctor: DoctorReport {
                backends: vec![BackendStatus {
                    label: "native".into(),
                    available: true,
                }],
                tools: vec![ToolStatus {
                    name: "iverilog",
                    purpose: "simulation",
                    stage: indie_tools::Stage::Simulation,
                    phase: 0,
                    found: true,
                    backend: Some("native".into()),
                    program: Some("C:/iverilog/bin/iverilog.exe".into()),
                    version: Some("12.0".into()),
                }],
            },
            tools_dir: "C:/Users/me/AppData/Local/indie".into(),
            tools: Some(indie_setup::Status {
                bundle: "oss-cad-suite".into(),
                tools_dir: "C:/Users/me/AppData/Local/indie".into(),
                pinned_version: "2026-11-26".into(),
                current: None,
                previous: None,
                up_to_date: false,
            }),
            wsl: WslState::NotInstalled,
            wsl_distros: vec![],
            docker: None,
            engine: Record {
                current: Some(engine.clone()),
                previous: None,
            },
        };
        let pdk = PdkStatus {
            name: "sky130A".into(),
            title: "SkyWater 130 nm".into(),
            node: "130 nm".into(),
            class: PdkClass::Fab,
            class_label: "Fab".into(),
            flow: "librelane".into(),
            manufacturable: true,
            banner: None,
            size_gb: 2.5,
            installed: Some(false),
        };
        let combined = serde_json::json!({
            "state": state,
            "detect": detect,
            "pdks": [pdk],
            "enable": EnableOutcome { ok: true, needs_reboot: true, needs_admin: false, output: "Restart".into() },
            "change": ChangeReport { engine, dropped: None },
            "diagnostics": diagnostics::Summary { path: "C:/Users/me/AppData/Roaming/dev.indiesilicon.studio/diagnostics/d.zip".into(), entries: vec!["README.txt".into()], bytes: 2048, sources_included: false },
            "update": UpdateInfo { configured: true, available: true, version: Some("0.2.0".into()), notes: None },
            "progress": ProgressPayload { step: "tools".into(), text: "Downloading".into(), done: Some(5), total: Some(10) },
        });
        let want = serde_json::to_string_pretty(&combined).unwrap() + "\n";
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../src/features/onboarding/fixtures/onboarding.json");
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &want).unwrap();
        }
        let have = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(
            have.replace("\r\n", "\n"),
            want,
            "fixture drifted; run UPDATE_FIXTURES=1 cargo test -p indie-app onboarding_fixture"
        );
    }
}
