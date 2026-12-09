//! The assistant screens' backend (Track Q, task Q4): model status and download, the autopilot
//! run and the guide search. Thin on purpose (hard rule 3): every command calls a function that
//! already lives in `indie-model`, `indie-core` (autopilot) or `indie-agent` (guide) and forwards
//! events to the webview. Nothing here downloads, creates or writes anything on its own: each
//! mutating command is the answer to a click.
//!
//! Events: `indie:model-pull` (download progress and its result) and `indie:autopilot-event`
//! (the core's `AutopilotEvent` stream plus the run id). The autopilot's `Approver` is a gate:
//! the run thread emits the proposal batch and waits; `autopilot_decide` opens the gate.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use indie_agent::autopilot::ProviderAuthor;
use indie_agent::claude::ClaudeProvider;
use indie_agent::guide::{self, Chunk};
use indie_agent::keys::{KeyringStore, resolve_api_key};
use indie_agent::{AgentSettings, LocalProvider, Provider};
use indie_core::autopilot::{
    self, ApproveAll, Approver, AutopilotEvent, Budget, CoreSteps, Decision, Io, ProposalBatch,
    Request, Step,
};
use indie_core::{CancelToken, Workspace};
use indie_model::{Catalog, CatalogModel, StatusEnv};
use indie_project::AgentProvider;
use serde::Serialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::Notify;

use crate::agent::Emit;

pub const PULL_EVENT: &str = "indie:model-pull";
pub const AUTOPILOT_EVENT: &str = "indie:autopilot-event";

/// A whole Verilog file plus its testbench fits in this (same cap as `indie build`).
const MAX_ROUND_OUTPUT_TOKENS: u32 = 6000;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------

/// Answers that arrived for a batch. The webview can only click after it saw the batch event, which
/// the engine emits before it asks the approver, so an answer may land first: keep it by batch number.
#[derive(Default)]
struct Gate {
    answers: Mutex<HashMap<u32, Decision>>,
    changed: Condvar,
}

/// The desktop `Approver`: blocks until `autopilot_decide` answers for this batch, or the run is
/// cancelled (which leaves the batch undecided, so nothing is written).
struct GateApprover {
    gate: Arc<Gate>,
}

impl Approver for GateApprover {
    fn decide(&mut self, batch: &ProposalBatch, cancel: &CancelToken) -> Decision {
        let mut answers = lock(&self.gate.answers);
        loop {
            if let Some(d) = answers.remove(&batch.batch) {
                return d;
            }
            if cancel.is_cancelled() {
                return Decision::Pending;
            }
            let (next, _) = self
                .gate
                .changed
                .wait_timeout(answers, Duration::from_millis(100))
                .unwrap_or_else(|e| e.into_inner());
            answers = next;
        }
    }
}

struct RunHandle {
    id: u64,
    cancel: CancelToken,
    gate: Arc<Gate>,
}

#[derive(Default)]
struct Core {
    pull: Mutex<Option<Arc<Notify>>>,
    run: Mutex<Option<RunHandle>>,
    next_run: AtomicU64,
}

/// The `State` the assistant commands share.
#[derive(Default)]
pub struct AssistantState(Arc<Core>);

impl AssistantState {
    /// The window closed: stop a running autopilot (its steps and their process trees, rule 6) and a
    /// running download.
    pub fn close(&self) {
        if let Some(r) = lock(&self.0.run).as_ref() {
            r.cancel.cancel();
        }
        if let Some(n) = lock(&self.0.pull).as_ref() {
            n.notify_one();
        }
    }
}

// ---------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------

/// The app-wide assistant choice (`<config>/agent.toml`, an `[agent]` table like indie.toml's).
/// It answers for every project that does not pick a provider itself, and with no project open.
static APP_AGENT_FILE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Called once at start-up with the app's config directory.
pub fn init_app_agent(config_dir: &Path) {
    let _ = APP_AGENT_FILE.set(config_dir.join("agent.toml"));
}

#[derive(serde::Deserialize, Default)]
struct AppAgentFile {
    #[serde(default)]
    agent: Option<indie_project::AgentSection>,
}

fn app_agent_section(file: &Path) -> Option<indie_project::AgentSection> {
    let text = std::fs::read_to_string(file).ok()?;
    toml::from_str::<AppAgentFile>(&text).ok()?.agent
}

/// The project's `[agent]` when it picks a provider; otherwise the project's limits with the
/// app-wide provider and model laid over them.
pub fn effective_section(
    project: Option<&indie_project::AgentSection>,
    app: Option<indie_project::AgentSection>,
) -> Option<indie_project::AgentSection> {
    if project.is_some_and(|p| p.provider.is_some()) {
        return project.cloned();
    }
    app.map(|app| overlay(project, app))
        .or_else(|| project.cloned())
}

/// `choice`'s provider and model over the project's limits.
pub fn overlay(
    project: Option<&indie_project::AgentSection>,
    choice: indie_project::AgentSection,
) -> indie_project::AgentSection {
    let mut out = project.cloned().unwrap_or_default();
    out.provider = choice.provider;
    out.local_base_url = choice.local_base_url.or(out.local_base_url);
    out.local_model = choice.local_model.or(out.local_model);
    out.local_num_ctx = choice.local_num_ctx.or(out.local_num_ctx);
    out.allow_remote = choice.allow_remote.or(out.allow_remote);
    out.model = choice.model.or(out.model);
    // A chat on this computer's model never inherits the default's remote address.
    if out.allow_remote != Some(true)
        && out.local_base_url.as_deref().is_some_and(|u| {
            indie_agent::LocalConfig {
                base_url: u.to_string(),
                ..Default::default()
            }
            .remote_host()
            .is_some()
        })
    {
        out.local_base_url = None;
    }
    out
}

/// A chat tab's own model as an `[agent]` section, checked like `indie model use`.
pub fn section_for(choice: ModelChoice) -> Result<indie_project::AgentSection, String> {
    use indie_project::{AgentProvider, AgentSection};
    match choice.provider.as_str() {
        "claude" => {
            let model = choice
                .model
                .map(|m| m.trim().to_string())
                .filter(|m| !m.is_empty());
            if let Some(m) = &model {
                indie_model::config::check_model_id(m).map_err(|e| e.to_string())?;
            }
            Ok(AgentSection {
                provider: Some(AgentProvider::Claude),
                model,
                ..Default::default()
            })
        }
        "local" => {
            let model = choice.model.unwrap_or_default().trim().to_string();
            if model.is_empty() {
                return Err("the model name is empty".into());
            }
            let endpoint = choice
                .endpoint
                .map(|e| e.trim().to_string())
                .filter(|e| !e.is_empty());
            if let Some(e) = &endpoint {
                indie_agent::LocalConfig {
                    base_url: e.clone(),
                    allow_remote: choice.allow_remote,
                    ..Default::default()
                }
                .checked_base()?;
            }
            Ok(AgentSection {
                provider: Some(AgentProvider::Local),
                local_model: Some(model),
                local_base_url: endpoint,
                allow_remote: Some(choice.allow_remote),
                ..Default::default()
            })
        }
        other => Err(format!("unknown provider '{other}'")),
    }
}

/// [`effective_section`] with the app-wide file read from disk.
pub fn agent_settings(project: Option<&indie_project::AgentSection>) -> AgentSettings {
    resolve_settings(project, None)
}

/// The one place the settings that answer are made (status, chat and Autopilot all use it, so
/// what the panel shows is what answers): the project's or the app-wide `[agent]`, a chat tab's
/// own model laid over that, and, when no local model is named, the best one already
/// downloaded, so nobody has to write `local_model` by hand.
pub fn resolve_settings(
    project: Option<&indie_project::AgentSection>,
    own: Option<indie_project::AgentSection>,
) -> AgentSettings {
    let app = APP_AGENT_FILE.get().and_then(|f| app_agent_section(f));
    resolve_with(project, app, own, || {
        let store = PathBuf::from(StatusEnv::from_process().store().path);
        let catalog = Catalog::builtin();
        let rec = indie_model::recommend(&indie_model::probe_hardware(), catalog).tag;
        pick_downloaded(&store, &rec, catalog)
    })
}

/// [`resolve_settings`] with the app-wide section and the downloaded-model lookup passed in.
fn resolve_with(
    project: Option<&indie_project::AgentSection>,
    app: Option<indie_project::AgentSection>,
    own: Option<indie_project::AgentSection>,
    downloaded: impl FnOnce() -> String,
) -> AgentSettings {
    let base = effective_section(project, app);
    let section = match own {
        Some(own) => Some(overlay(base.as_ref(), own)),
        None => base,
    };
    let mut settings = AgentSettings::from_env(section.as_ref());
    if settings.local.model.trim().is_empty() && settings.local.remote_host().is_none() {
        settings.local.model = downloaded();
    }
    settings
}

/// The settings that answer for `root` (or for no project), and the file a new choice is saved
/// in: the project's indie.toml when it picks its own provider, else the app-wide file.
fn settings_at(root: Option<&str>) -> (AgentSettings, Option<PathBuf>) {
    let project = root
        .filter(|r| !r.trim().is_empty())
        .and_then(|r| indie_project::Project::discover(Path::new(r)).ok());
    let section = project.as_ref().and_then(|p| p.manifest.agent.as_ref());
    let target = match &project {
        Some(p) if section.is_some_and(|s| s.provider.is_some()) => {
            Some(p.root().join(indie_project::MANIFEST_FILE))
        }
        _ => APP_AGENT_FILE.get().cloned(),
    };
    (agent_settings(section), target)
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

fn manifest_or_err(manifest: Option<PathBuf>) -> Result<PathBuf, String> {
    manifest.ok_or_else(|| "no place to save the choice (no config directory)".into())
}

// ---------------------------------------------------------------------------------------
// Model status, catalog, recommendation
// ---------------------------------------------------------------------------------------

/// Who answers, and everything the local setup says. The key never appears.
#[derive(Debug, Serialize)]
pub struct ModelStatusView {
    /// `claude` or `local`: the provider the assistant uses now.
    pub provider: &'static str,
    /// The model that answers (the local model name for `local`).
    pub model: String,
    pub claude_model: String,
    pub claude_configured: bool,
    pub allow_remote: bool,
    pub local: indie_model::Status,
    /// The Ollama on this computer, when the model that answers is on a remote server (so the
    /// Ollama section and the chat model list still show it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ollama: Option<indie_model::Status>,
}

/// The catalog entry plus the label the picker shows.
#[derive(Debug, Serialize)]
pub struct CatalogEntry {
    #[serde(flatten)]
    pub model: CatalogModel,
    pub licence_label: String,
}

#[derive(Debug, Serialize)]
pub struct CatalogView {
    pub checked: String,
    pub default_family: String,
    pub models: Vec<CatalogEntry>,
}

pub fn catalog_view() -> CatalogView {
    let c = Catalog::builtin();
    CatalogView {
        checked: c.meta.checked.clone(),
        default_family: c.meta.default_family.clone(),
        models: c
            .models
            .iter()
            .map(|m| CatalogEntry {
                licence_label: m.licence_label(),
                model: m.clone(),
            })
            .collect(),
    }
}

#[derive(Debug, Serialize)]
pub struct RecommendView {
    pub hardware: indie_model::Hardware,
    pub recommendation: indie_model::Recommendation,
}

/// Read-only: asks the (loopback) server what it has. Starts, installs and downloads nothing.
#[tauri::command]
pub async fn model_status(
    root: Option<String>,
    choice: Option<ModelChoice>,
) -> Result<ModelStatusView, String> {
    let (mut settings, _) = settings_at(root.as_deref());
    // A chat tab with its own model: report that one, like the agent will use it.
    if let Some(choice) = choice {
        let own = section_for(choice)?;
        let project = root
            .as_deref()
            .filter(|r| !r.trim().is_empty())
            .and_then(|r| indie_project::Project::discover(Path::new(r)).ok());
        settings = resolve_settings(
            project.as_ref().and_then(|p| p.manifest.agent.as_ref()),
            Some(own),
        );
    }
    let env = blocking(|| Ok(StatusEnv::from_process())).await?;
    let local = indie_model::status(&settings.local, &env).await;
    let ollama = match this_computer(&settings.local, &env).await {
        Some(cfg) => Some(indie_model::status(&cfg, &env).await),
        None => None,
    };
    let claude_configured = blocking(|| {
        Ok(indie_agent::keys::resolve_api_key_with(
            std::env::var(indie_agent::keys::API_KEY_ENV).ok(),
            &KeyringStore,
        )
        .map(|k| k.is_some())
        .unwrap_or(false))
    })
    .await?;
    let local_active = settings.provider == AgentProvider::Local;
    Ok(ModelStatusView {
        provider: if local_active { "local" } else { "claude" },
        model: settings.active_model().to_string(),
        claude_model: settings.model.clone(),
        claude_configured,
        allow_remote: settings.local.allow_remote,
        local,
        ollama,
    })
}

/// On app start: when the assistant answers with a local model that is downloaded, starts Ollama if it
/// is not running. `None`: nothing to do (a cloud model, or Ollama already answers).
#[tauri::command]
pub async fn model_autostart(root: Option<String>) -> Result<Option<String>, String> {
    let (settings, _) = settings_at(root.as_deref());
    if settings.provider != AgentProvider::Local {
        return Ok(None);
    }
    let env = blocking(|| Ok(StatusEnv::from_process())).await?;
    let cfg = this_computer(&settings.local, &env)
        .await
        .unwrap_or(settings.local);
    Ok(
        match indie_model::start_ollama(&cfg, &env, std::time::Duration::from_secs(20)).await {
            indie_model::StartResult::AlreadyRunning | indie_model::StartResult::Started => None,
            indie_model::StartResult::NotStarted(why) => Some(why),
        },
    )
}

/// Ollama's default address, when `local` points at a remote server (`None` when it is already
/// this computer), with a model that is downloaded: the recommended one first, then the rest of
/// the catalog, each as its prepared `-indie` copy when there is one. Nothing downloaded: the
/// recommended one, so the Ollama section offers it.
async fn this_computer(
    local: &indie_agent::LocalConfig,
    env: &StatusEnv,
) -> Option<indie_agent::LocalConfig> {
    local.remote_host()?;
    let store = PathBuf::from(env.store().path);
    let model = blocking(move || {
        let catalog = Catalog::builtin();
        let rec = indie_model::recommend(&indie_model::probe_hardware(), catalog).tag;
        Ok(pick_downloaded(&store, &rec, catalog))
    })
    .await
    .ok()?;
    Some(indie_agent::LocalConfig {
        model,
        ..Default::default()
    })
}

fn pick_downloaded(store: &Path, rec: &str, catalog: &Catalog) -> String {
    std::iter::once(rec)
        .chain(catalog.models.iter().map(|m| m.tag.as_str()))
        .flat_map(|t| [format!("{t}-indie"), t.to_string()])
        .find(|t| indie_model::manifest_path(store, t).is_some_and(|p| p.is_file()))
        .unwrap_or_else(|| rec.to_string())
}

#[tauri::command]
pub fn model_catalog() -> CatalogView {
    catalog_view()
}

#[tauri::command]
pub async fn model_recommend() -> Result<RecommendView, String> {
    blocking(|| {
        let hardware = indie_model::probe_hardware();
        let recommendation = indie_model::recommend(&hardware, Catalog::builtin());
        Ok(RecommendView {
            hardware,
            recommendation,
        })
    })
    .await
}

// ---------------------------------------------------------------------------------------
// Download (only when the person clicks), prepare, use
// ---------------------------------------------------------------------------------------

/// Starts a download through Ollama. Returns at once; progress and the result come as
/// `indie:model-pull` events. `accept_licence` must name the model's licence id (the checkbox).
#[tauri::command]
pub async fn model_pull(
    app: AppHandle,
    state: State<'_, AssistantState>,
    root: Option<String>,
    tag: String,
    accept_licence: Option<String>,
) -> Result<(), String> {
    let core = state.0.clone();
    let cancel = Arc::new(Notify::new());
    {
        let mut slot = lock(&core.pull);
        if slot.is_some() {
            return Err("a download is already running; cancel it or wait".into());
        }
        *slot = Some(cancel.clone());
    }
    let (settings, _) = settings_at(root.as_deref());
    let env = blocking(|| Ok(StatusEnv::from_process())).await?;
    let emit: Emit = Arc::new(move |payload| {
        let _ = app.emit(PULL_EVENT, payload);
    });
    tauri::async_runtime::spawn(async move {
        let on_event = {
            let emit = emit.clone();
            let tag = tag.clone();
            move |e: &indie_model::PullEvent| {
                emit(json!({"type": "progress", "tag": tag, "event": e}));
            }
        };
        let waiter = cancel.clone();
        let result = indie_model::pull(
            &settings.local,
            Catalog::builtin(),
            &env,
            &tag,
            accept_licence.as_deref(),
            on_event,
            async move { waiter.notified().await },
        )
        .await;
        *lock(&core.pull) = None;
        emit(json!({"type": "result", "tag": tag, "result": result}));
    });
    Ok(())
}

/// Stops the running download. Ollama keeps the finished layers: pulling again resumes.
#[tauri::command]
pub fn model_pull_cancel(state: State<'_, AssistantState>) -> bool {
    match lock(&state.0.pull).as_ref() {
        Some(n) => {
            n.notify_one();
            true
        }
        None => false,
    }
}

/// Creates `<tag>-indie` with a larger context window and records it in `indie.toml`.
#[tauri::command]
pub async fn model_prepare(
    root: Option<String>,
    tag: String,
) -> Result<indie_model::PrepareResult, String> {
    let (settings, manifest) = settings_at(root.as_deref());
    indie_model::prepare(&settings.local, &tag, None, manifest.as_deref())
        .await
        .map_err(|e| format!("{e:#}"))
}

/// Sets the folder Ollama keeps models in: the user's `OLLAMA_MODELS` (Windows: the user
/// environment, with the change announced so a newly started Ollama sees it) and this process's
/// copy, so the status shows it. Ollama reads it when it starts; models already downloaded stay
/// where they are.
#[tauri::command]
pub async fn model_set_store(path: String) -> Result<(), String> {
    let dir = PathBuf::from(path.trim());
    if !dir.is_absolute() {
        return Err("choose a full folder path".into());
    }
    blocking(move || {
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        #[cfg(windows)]
        {
            // The path goes in through the child's environment, never into the script text.
            let out = indie_exec::process::hide_console(&mut std::process::Command::new(
                "powershell.exe",
            ))
            .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "[Environment]::SetEnvironmentVariable('OLLAMA_MODELS', $env:INDIE_NEW_OLLAMA_MODELS, 'User')",
                ])
                .env("INDIE_NEW_OLLAMA_MODELS", &dir)
                .output()
                .map_err(|e| format!("powershell: {e}"))?;
            if !out.status.success() {
                return Err(format!(
                    "could not save OLLAMA_MODELS: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
        }
        #[cfg(not(windows))]
        return Err("set OLLAMA_MODELS for the Ollama service (see the Ollama docs), then restart it".into());
        // SAFETY: as in settings::apply_env, a user action on the command thread; tools read it later.
        #[allow(unreachable_code)]
        unsafe {
            std::env::set_var("OLLAMA_MODELS", &dir)
        };
        Ok(())
    })
    .await
}

/// What the person chose: the cloud model, or a local model (optionally at an own endpoint).
#[derive(Debug, Clone, serde::Deserialize)]
pub struct ModelChoice {
    pub provider: String,
    pub model: Option<String>,
    pub endpoint: Option<String>,
    #[serde(default)]
    pub allow_remote: bool,
}

/// Saves the choice where [`settings_at`] reads it (`[agent]` of the project or of the app file). Refuses a remote endpoint unless
/// `allow_remote` is set.
#[tauri::command]
pub async fn model_use(root: Option<String>, choice: ModelChoice) -> Result<(), String> {
    let (_, manifest) = settings_at(root.as_deref());
    let manifest = manifest_or_err(manifest)?;
    if !manifest.exists() {
        if let Some(dir) = manifest.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::write(
            &manifest,
            "# IndieSilicon: the assistant model for projects that do not choose their own.
",
        )
        .map_err(|e| format!("{}: {e}", manifest.display()))?;
    }
    blocking(move || {
        match choice.provider.as_str() {
            "claude" => indie_model::config::use_claude(&manifest, choice.model.as_deref()),
            "local" => indie_model::config::use_local(
                &manifest,
                choice.endpoint.as_deref(),
                choice.model.as_deref().unwrap_or(""),
                choice.allow_remote,
            ),
            other => return Err(format!("unknown provider '{other}'")),
        }
        .map_err(|e| format!("{e:#}"))
    })
    .await
}

/// Saves the API key of the cloud endpoint at `url` (OpenAI, Gemini, OpenRouter, ...) in the OS
/// keychain, under that host only, so it is never sent to another server. An empty key removes it.
#[tauri::command]
pub async fn endpoint_key_set(url: String, key: String) -> Result<(), String> {
    use indie_agent::keys::{ApiKey, EndpointKeyStore, KeyStore};
    let cfg = indie_agent::LocalConfig {
        base_url: url,
        allow_remote: true,
        ..Default::default()
    };
    let host = cfg
        .remote_host()
        .ok_or("a server on this machine needs no API key")?;
    let store = EndpointKeyStore::for_host(&host);
    blocking(move || {
        let key = key.trim().to_string();
        if key.is_empty() {
            store.clear()
        } else {
            store.set(&ApiKey::new(key))
        }
        .map_err(|e| e.to_string())
    })
    .await
}

/// Is `url` one of the few addresses the assistant screens may open: the Ollama download page and
/// the licence pages of the catalog models.
pub fn allowed_link(url: &str) -> bool {
    url == indie_model::status::OLLAMA_DOWNLOAD_URL
        || Catalog::builtin()
            .models
            .iter()
            .any(|m| m.licence_url == url)
}

/// Opens one allow-listed page in the default browser (argument vector, no shell). It never
/// installs anything.
#[tauri::command]
pub fn assistant_open_link(url: String) -> Result<(), String> {
    if !allowed_link(&url) {
        return Err("this address is not one the assistant opens".into());
    }
    open_in_browser(&url)
}

/// Opens `url` in the default browser (argument vector, no shell). Callers decide which
/// addresses are allowed.
pub fn open_in_browser(url: &str) -> Result<(), String> {
    let (program, args): (&str, Vec<&str>) = if cfg!(windows) {
        ("rundll32.exe", vec!["url.dll,FileProtocolHandler", url])
    } else if cfg!(target_os = "macos") {
        ("open", vec![url])
    } else {
        ("xdg-open", vec![url])
    };
    std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not open the browser: {e}"))
}

// ---------------------------------------------------------------------------------------
// Guide
// ---------------------------------------------------------------------------------------

/// The excerpts the guide would hand the model for `question`. Same call as the context block.
pub fn guide_sources(ws: &Workspace, question: &str, provider: &str) -> Vec<Chunk> {
    if guide::guide_enabled(ws.project.manifest.agent.as_ref(), provider) {
        guide::retrieve(question, Some(ws))
    } else {
        Vec::new()
    }
}

/// Searches the docs and the open project for `question` (no model, no network).
#[tauri::command]
pub async fn guide_search(root: Option<String>, question: String) -> Result<Vec<Chunk>, String> {
    blocking(move || {
        let ws = root
            .filter(|r| !r.trim().is_empty())
            .and_then(|r| Workspace::open(Path::new(&r)).ok());
        Ok(guide::retrieve(&question, ws.as_ref()))
    })
    .await
}

// ---------------------------------------------------------------------------------------
// Autopilot
// ---------------------------------------------------------------------------------------

/// What the panel asks for. `rtl` non-empty: "use my own RTL files" (no prompt, no model unless
/// `repair`).
#[derive(Debug, Clone, serde::Deserialize)]
pub struct AutopilotArgs {
    pub prompt: Option<String>,
    #[serde(default)]
    pub rtl: Vec<String>,
    #[serde(default)]
    pub tb: Vec<String>,
    #[serde(default)]
    pub repair: bool,
    pub until: Option<String>,
    pub formal: Option<bool>,
    #[serde(default)]
    pub approve_all: bool,
    /// The active chat tab's own model, so a run uses the model the chat shows (None: the default).
    #[serde(default)]
    pub choice: Option<ModelChoice>,
}

fn make_provider(settings: &AgentSettings) -> Result<Arc<dyn Provider>, String> {
    if settings.provider == AgentProvider::Local {
        return Ok(Arc::new(
            LocalProvider::new(&settings.local).map_err(|e| e.to_string())?,
        ));
    }
    let (key, _) = resolve_api_key(&KeyringStore)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "no API key is configured (Settings, Anthropic API key)".to_string())?;
    Ok(Arc::new(ClaudeProvider::new(key, &settings.model)))
}

/// Everything one run needs, checked before the thread starts so a bad request is an error to the
/// caller and not a half-started run.
fn prepare_run(
    root: &str,
    args: &AutopilotArgs,
) -> Result<(Workspace, Request, Budget, Option<ProviderAuthor>), String> {
    let mut ws = Workspace::open(Path::new(root)).map_err(|e| format!("{e:#}"))?;
    let prompt = args
        .prompt
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty());
    if prompt.is_some() && !args.rtl.is_empty() {
        return Err("describe a block or use your own files, not both".into());
    }
    if prompt.is_none() && args.rtl.is_empty() && !args.repair {
        return Err("describe the block you want, or choose your own RTL files".into());
    }
    if !args.rtl.is_empty() {
        autopilot::override_sources(&mut ws, &args.rtl, &args.tb).map_err(|e| format!("{e:#}"))?;
    }
    let budget = Budget::from_section(ws.project.manifest.agent.as_ref());
    let project = ws.project.manifest.agent.as_ref();
    let settings = resolve_settings(project, args.choice.clone().map(section_for).transpose()?);
    let mut req = Request::new(prompt.map(str::to_string));
    req.repair = args.repair;
    req.approve_all = args.approve_all;
    req.formal = args.formal;
    req.until = match args.until.as_deref() {
        None => Step::Signoff,
        Some(s) => Step::parse(s).ok_or_else(|| format!("unknown step '{s}'"))?,
    };
    let author = if prompt.is_some() || args.repair {
        let provider = make_provider(&settings)?;
        req.provider = settings.provider_label();
        req.model = settings.active_model().to_string();
        Some(ProviderAuthor::new(
            provider,
            settings.max_output_tokens.min(MAX_ROUND_OUTPUT_TOKENS),
        ))
    } else {
        None
    };
    Ok((ws, req, budget, author))
}

/// Starts a run. Returns its id; the events stream as `indie:autopilot-event`. One run at a time.
#[tauri::command]
pub async fn autopilot_start(
    app: AppHandle,
    state: State<'_, AssistantState>,
    root: String,
    args: AutopilotArgs,
) -> Result<u64, String> {
    let core = state.0.clone();
    let project = PathBuf::from(&root);
    let emit: Emit = Arc::new(move |payload| {
        // A step the autopilot ran is a normal run: the stages, Runs, schematic and flow page update as
        // if it had been started from its own button.
        if let Some(done) = step_run(&project, &payload) {
            let _ = app.emit(crate::commands::RUN_FINISHED, done);
        }
        let _ = app.emit(AUTOPILOT_EVENT, payload);
    });
    start_run(core, root, args, emit).await
}

/// The `run.json` of a finished autopilot step, as the `indie:run-finished` payload (the webview
/// validates the record). `run_id` is "autopilot", which no run started in the webview uses.
fn step_run(root: &Path, payload: &Value) -> Option<Value> {
    let event = &payload["event"];
    if event["type"] != "step_finished" {
        return None;
    }
    let dir = root.join(event["run_dir"].as_str()?);
    let text = std::fs::read_to_string(dir.join("run.json")).ok()?;
    let record: Value = serde_json::from_str(&text).ok()?;
    Some(json!({"run_id": "autopilot", "record": record}))
}

async fn start_run(
    core: Arc<Core>,
    root: String,
    args: AutopilotArgs,
    emit: Emit,
) -> Result<u64, String> {
    if lock(&core.run).is_some() {
        return Err("an autopilot run is already going; stop it or wait".into());
    }
    let approve_all = args.approve_all;
    let (ws, req, budget, author) = blocking(move || prepare_run(&root, &args)).await?;
    let (id, cancel, gate) = {
        let mut slot = lock(&core.run);
        if slot.is_some() {
            return Err("an autopilot run is already going; stop it or wait".into());
        }
        let id = core.next_run.fetch_add(1, Ordering::SeqCst) + 1;
        let handle = RunHandle {
            id,
            cancel: CancelToken::new(),
            gate: Arc::new(Gate::default()),
        };
        let out = (id, handle.cancel.clone(), handle.gate.clone());
        *slot = Some(handle);
        out
    };
    let finished = core.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut ws = ws;
        let mut author = author;
        let mut approver: Box<dyn Approver> = if approve_all {
            Box::new(ApproveAll)
        } else {
            Box::new(GateApprover { gate })
        };
        let events = emit.clone();
        let mut sink = move |e: &AutopilotEvent| {
            let event = serde_json::to_value(e).unwrap_or(Value::Null);
            events(json!({"run": id, "ts_ms": now_ms(), "event": event}));
        };
        let result = autopilot::run(
            &mut ws,
            &req,
            &budget,
            Io {
                author: author.as_mut().map(|a| a as &mut dyn autopilot::Author),
                approver: approver.as_mut(),
                runner: &CoreSteps::new(),
                sink: &mut sink,
                cancel,
            },
        );
        if let Err(e) = result {
            // The run could not even start (for example the run folder): no `finished` event came.
            emit(
                json!({"run": id, "ts_ms": now_ms(), "event": {"type": "error", "message": format!("{e:#}")}}),
            );
        }
        let mut slot = lock(&finished.run);
        if slot.as_ref().is_some_and(|r| r.id == id) {
            *slot = None;
        }
    });
    Ok(id)
}

/// Answers a proposal batch: `approve`, `reject` or `pending` (leave it; the run ends as waiting
/// for approval). Returns false when no run is going.
#[tauri::command]
pub fn autopilot_decide(
    state: State<'_, AssistantState>,
    batch: u32,
    decision: String,
) -> Result<bool, String> {
    decide(&state.0, batch, &decision)
}

fn decide(core: &Core, batch: u32, decision: &str) -> Result<bool, String> {
    let decision = match decision {
        "approve" => Decision::Approve,
        "reject" => Decision::Reject,
        "pending" => Decision::Pending,
        other => return Err(format!("unknown decision '{other}'")),
    };
    let slot = lock(&core.run);
    let Some(run) = slot.as_ref() else {
        return Ok(false);
    };
    lock(&run.gate.answers).insert(batch, decision);
    run.gate.changed.notify_all();
    Ok(true)
}

/// Stops the run: the token reaches the running step and the model call, and the process tree is
/// killed by core (rule 6).
#[tauri::command]
pub fn autopilot_cancel(state: State<'_, AssistantState>) -> bool {
    match lock(&state.0.run).as_ref() {
        Some(r) => {
            r.cancel.cancel();
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod app_agent_tests {
    use super::effective_section;
    use indie_project::{AgentProvider, AgentSection};

    fn local(model: &str) -> AgentSection {
        AgentSection {
            provider: Some(AgentProvider::Local),
            local_model: Some(model.into()),
            ..Default::default()
        }
    }

    #[test]
    fn a_project_that_picks_a_provider_wins_otherwise_the_app_choice_applies() {
        let own = local("project-model");
        let app = local("app-model");
        assert_eq!(effective_section(Some(&own), Some(app.clone())), Some(own));

        let limits = AgentSection {
            max_iterations: Some(7),
            ..Default::default()
        };
        let got = effective_section(Some(&limits), Some(app.clone())).unwrap();
        assert_eq!(got.local_model.as_deref(), Some("app-model"));
        assert_eq!(got.provider, Some(AgentProvider::Local));
        assert_eq!(got.max_iterations, Some(7), "the project's limits stay");

        assert_eq!(effective_section(None, Some(app.clone())), Some(app));
        assert_eq!(effective_section(None, None), None);
    }

    #[test]
    fn a_tab_model_is_checked_like_model_use() {
        use super::{ModelChoice, section_for};
        let c = |p: &str, m: Option<&str>, e: Option<&str>, r: bool| ModelChoice {
            provider: p.into(),
            model: m.map(str::to_string),
            endpoint: e.map(str::to_string),
            allow_remote: r,
        };
        assert_eq!(
            section_for(c("claude", None, None, false))
                .unwrap()
                .provider,
            Some(AgentProvider::Claude)
        );
        let local = section_for(c("local", Some("qwen2.5-coder:7b"), None, false)).unwrap();
        assert_eq!(local.local_model.as_deref(), Some("qwen2.5-coder:7b"));
        assert!(section_for(c("local", Some(" "), None, false)).is_err());
        assert!(
            section_for(c(
                "local",
                Some("m"),
                Some("https://api.openai.com/v1"),
                false
            ))
            .is_err()
        );
        assert!(
            section_for(c(
                "local",
                Some("m"),
                Some("https://api.openai.com/v1"),
                true
            ))
            .is_ok()
        );
        assert!(section_for(c("gemini", None, None, false)).is_err());
    }
}

/// Which Autopilot steps would run now and what the others need (`indie build --check`).
/// `writes_design`: the run starts from a description (the model writes the testbench too).
#[tauri::command]
pub async fn autopilot_readiness(
    root: String,
    writes_design: bool,
) -> Result<Vec<indie_core::autopilot::Readiness>, String> {
    blocking(move || {
        let ws = Workspace::open(Path::new(&root)).map_err(|e| format!("{e:#}"))?;
        Ok(indie_core::autopilot::readiness(&ws, writes_design))
    })
    .await
}
