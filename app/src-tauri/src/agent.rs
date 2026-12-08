//! The AI side panel's backend: Tauri commands that drive `indie-agent`'s orchestrator and
//! stream its events to the webview.
//!
//! - The API key is read here, in Rust, and handed to the provider. It never crosses to the
//!   webview: `agent_status` reports only *whether* and *where* a key is configured.
//! - The agent acts only through `IndieToolHost` (ADR-005). Edits come back as proposals. This
//!   module remembers each proposal under an id; the webview approves by id, so it can never
//!   ask for text the agent did not propose. Applying goes through `apply_edit`, which refuses
//!   a file that changed since the proposal.
//! - `AgentCore` has no Tauri types, so the whole loop is tested with a scripted provider.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use indie_agent::claude::{ANTHROPIC_API_URL, ClaudeProvider, request_preview};
use indie_agent::context::agent_context;
use indie_agent::edits::{extract_proposed_edits, latest_per_path};
use indie_agent::keys::{KeySource, KeyStore, KeyringStore, resolve_api_key};
use indie_agent::prompt::SYSTEM_PROMPT;
use indie_agent::{
    AgentEvent, AgentSettings, ContentBlock, LocalProvider, Message, Orchestrator,
    OrchestratorConfig, Provider, ProviderRequest,
};
use indie_core::{CancelToken, Workspace, chats};
use indie_project::AgentProvider;
use indie_toolhost::paths::resolve_within_root;
use indie_toolhost::{ProposedEdit, ToolHost};
use serde::Serialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::mpsc;

/// Tauri event carrying one [`AgentPayload`].
pub const AGENT_EVENT: &str = "indie:agent-event";

/// Sends one JSON payload to the webview (or, in tests, to a vector).
pub type Emit = Arc<dyn Fn(Value) + Send + Sync>;

const NO_KEY: &str = "no API key is configured. Run `indie auth login` in a terminal (or set ANTHROPIC_API_KEY), then press Check again";
const GONE: &str =
    "this proposal is no longer available (it was applied, rejected or replaced by a newer one)";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// What the webview receives: the turn the event belongs to, when it happened, and the event.
/// `event.type` is an [`AgentEvent`] tag, or one of the extra tags `edit_proposed` and
/// `edit_superseded`.
#[derive(Debug, Clone, Serialize)]
pub struct AgentPayload {
    pub turn: u64,
    pub ts_ms: u64,
    pub event: Value,
}

/// Where a key comes from, and which model would answer. Never the key itself.
#[derive(Debug, Clone, Serialize)]
pub struct AgentStatus {
    pub configured: bool,
    pub source: Option<KeySource>,
    pub model: String,
    /// The keychain failed (not "no key"). Shown next to the empty state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// An applied edit, for the editor to refresh.
#[derive(Debug, Clone, Serialize)]
pub struct AppliedEdit {
    pub path: String,
    pub new_content: String,
}

struct PendingEdit {
    edit: ProposedEdit,
    root: PathBuf,
}

struct Running {
    turn: u64,
    cancel: CancelToken,
}

#[derive(Default)]
struct Session {
    running: Option<Running>,
    edits: HashMap<String, PendingEdit>,
    /// What the person did since the model last spoke ("applied your edit to x"). Sent with
    /// the next message so the model knows.
    notes: Vec<String>,
    workspace: Option<(PathBuf, Arc<Workspace>)>,
}

/// One conversation (one chat tab of the panel).
pub struct AgentCore {
    history: tokio::sync::Mutex<Vec<Message>>,
    /// This tab's own model; `None` follows the project's or the app-wide choice.
    choice: Mutex<Option<indie_project::AgentSection>>,
    session: Mutex<Session>,
    /// The saved chat this conversation writes to (ADR-019); `None` until its first turn completes.
    chat: Mutex<Option<ChatBinding>>,
    next_turn: AtomicU64,
    next_edit: AtomicU64,
}

#[derive(Clone)]
struct ChatBinding {
    id: String,
    created_ms: u64,
}

impl Default for AgentCore {
    fn default() -> Self {
        Self {
            history: tokio::sync::Mutex::new(Vec::new()),
            choice: Mutex::new(None),
            session: Mutex::new(Session::default()),
            chat: Mutex::new(None),
            next_turn: AtomicU64::new(1),
            next_edit: AtomicU64::new(1),
        }
    }
}

/// The `State` the commands share: one conversation per chat tab, by tab id.
#[derive(Default)]
pub struct AgentState(Mutex<HashMap<String, Arc<AgentCore>>>);

impl AgentState {
    fn core(&self, session: Option<&str>) -> Arc<AgentCore> {
        lock(&self.0)
            .entry(session.unwrap_or("main").to_string())
            .or_default()
            .clone()
    }
}

impl AgentCore {
    /// The workspace of `root`, reused while the same project stays open. Opening another
    /// project starts a fresh conversation.
    pub fn workspace_for(&self, root: &Path) -> Result<Arc<Workspace>, String> {
        {
            let s = lock(&self.session);
            if let Some((r, ws)) = &s.workspace
                && r == root
            {
                return Ok(ws.clone());
            }
        }
        let ws = Arc::new(Workspace::open(root).map_err(|e| format!("{e:#}"))?);
        let mut s = lock(&self.session);
        s.edits.clear();
        s.notes.clear();
        s.workspace = Some((root.to_path_buf(), ws.clone()));
        drop(s);
        // A conversation about another project makes no sense; drop it when idle. Its saved
        // chat stays in the old project's history.
        if let Ok(mut h) = self.history.try_lock() {
            h.clear();
            *lock(&self.chat) = None;
        }
        Ok(ws)
    }

    /// Reserves the turn slot. Fails while another turn is still running.
    fn begin_turn(&self) -> Result<(u64, CancelToken), String> {
        let mut s = lock(&self.session);
        if s.running.is_some() {
            return Err("the assistant is still answering; stop it or wait".into());
        }
        let turn = self.next_turn.fetch_add(1, Ordering::SeqCst);
        let cancel = CancelToken::new();
        s.running = Some(Running {
            turn,
            cancel: cancel.clone(),
        });
        Ok((turn, cancel))
    }

    fn finish_turn(&self, turn: u64) {
        let mut s = lock(&self.session);
        if s.running.as_ref().is_some_and(|r| r.turn == turn) {
            s.running = None;
        }
    }

    /// Starts answering `message` in the background and returns the turn id. Events arrive
    /// through `emit`; the last one of a turn is `turn_complete`, `cancelled` or `error`.
    /// Must be called inside a tokio runtime (Tauri's async commands are).
    pub fn start_turn(
        self: &Arc<Self>,
        ws: Arc<Workspace>,
        provider: Arc<dyn Provider>,
        settings: AgentSettings,
        message: String,
        emit: Emit,
    ) -> Result<u64, String> {
        let (turn, cancel) = self.begin_turn()?;
        let notes = std::mem::take(&mut lock(&self.session).notes);
        let core = self.clone();
        tokio::spawn(async move {
            let root = ws.project.root().to_path_buf();
            let provider_name = provider_name(settings.provider);
            let (context, sources) = {
                let (ws, message, notes) = (ws.clone(), message.clone(), notes.clone());
                tokio::task::spawn_blocking(move || {
                    let sources = crate::assistant::guide_sources(&ws, &message, provider_name);
                    (build_context(&ws, &message, &notes, provider_name), sources)
                })
                .await
                .unwrap_or((None, Vec::new()))
            };
            // The excerpts the guide gave the model, so the panel can list them as "Sources used".
            if !sources.is_empty() {
                emit(
                    serde_json::to_value(AgentPayload {
                        turn,
                        ts_ms: now_ms(),
                        event: json!({"type": "guide_sources", "sources": sources}),
                    })
                    .unwrap_or(Value::Null),
                );
            }
            let (tx, rx) = mpsc::unbounded_channel();
            let consumer = tokio::spawn(consume(core.clone(), turn, root.clone(), rx, emit));
            let host: Arc<dyn ToolHost> = Arc::new(indie_core::toolhost::IndieToolHost::shared(ws));
            let config = OrchestratorConfig {
                max_iterations: settings.max_iterations,
                max_output_tokens: settings.max_output_tokens,
                ..Default::default()
            };
            let orch = Orchestrator::with_config(provider, host, config);
            let notices = tx.clone();
            let outcome = {
                let mut history = core.history.lock().await;
                let outcome = orch
                    .run_turn(&mut history, message, context, cancel, tx)
                    .await;
                // Only a completed turn is saved, so a saved chat never has a tool call
                // without its result.
                if outcome.is_ok()
                    && let Err(e) = core.save_chat(&root, &settings, &history)
                {
                    let _ = notices.send(AgentEvent::Notice {
                        message: format!("This chat could not be saved to the history: {e:#}"),
                    });
                }
                outcome
            };
            if outcome.is_err() {
                // The turn left no trace in the history, so the model never saw these notes.
                let mut s = lock(&core.session);
                let mut restored = notes;
                restored.append(&mut s.notes);
                s.notes = restored;
            }
            let _ = consumer.await;
            core.finish_turn(turn);
        });
        Ok(turn)
    }

    /// Asks the running turn (and the tool it is running) to stop.
    pub fn cancel(&self) -> bool {
        match &lock(&self.session).running {
            Some(r) => {
                r.cancel.cancel();
                true
            }
            None => false,
        }
    }

    /// Writes the conversation to its saved chat, making the chat on the first save.
    fn save_chat(
        &self,
        root: &Path,
        settings: &AgentSettings,
        history: &[Message],
    ) -> anyhow::Result<()> {
        let binding = lock(&self.chat)
            .get_or_insert_with(|| ChatBinding {
                id: chats::new_id(),
                created_ms: chats::now_ms(),
            })
            .clone();
        let model = if settings.provider == AgentProvider::Local {
            settings.local.model.clone()
        } else {
            settings.model.clone()
        };
        let messages = history
            .iter()
            .map(serde_json::to_value)
            .collect::<Result<Vec<_>, _>>()?;
        chats::save(
            root,
            &chats::record(&binding.id, Some(binding.created_ms), &model, messages),
        )
    }

    /// The saved chat this conversation writes to.
    fn chat_id(&self) -> Option<String> {
        lock(&self.chat).as_ref().map(|c| c.id.clone())
    }

    /// Continues saved chat `chat`: its messages become this conversation, and later turns
    /// write to the same file. Pending proposals and notes of the old conversation are dropped.
    async fn open_chat(&self, chat: &chats::Chat) -> Result<(), String> {
        let messages = chat
            .messages
            .iter()
            .map(|m| serde_json::from_value::<Message>(m.clone()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("the saved chat could not be read: {e}"))?;
        if lock(&self.session).running.is_some() {
            return Err("the assistant is still answering in this tab; stop it first".into());
        }
        *self.history.lock().await = messages;
        let mut s = lock(&self.session);
        s.edits.clear();
        s.notes.clear();
        *lock(&self.chat) = Some(ChatBinding {
            id: chat.id.clone(),
            created_ms: chat.created_ms,
        });
        Ok(())
    }

    /// Stops any running turn and forgets the conversation and every pending proposal.
    /// Returns the lowest turn id that can still belong to the new conversation. The saved chat
    /// stays in the history; the next turn starts a new one.
    pub async fn reset(&self) -> u64 {
        self.cancel();
        let mut history = self.history.lock().await;
        history.clear();
        *lock(&self.chat) = None;
        let mut s = lock(&self.session);
        s.edits.clear();
        s.notes.clear();
        self.next_turn.load(Ordering::SeqCst)
    }

    /// Applies a proposal the agent made. Stale files are refused with the core's message,
    /// and the proposal stays pending so the person can dismiss it.
    pub fn apply_edit(&self, edit_id: &str) -> Result<AppliedEdit, String> {
        let (edit, root) = {
            let s = lock(&self.session);
            let p = s.edits.get(edit_id).ok_or_else(|| GONE.to_string())?;
            (p.edit.clone(), p.root.clone())
        };
        indie_toolhost::edit::apply_edit(&root, &edit).map_err(|e| e.to_string())?;
        let mut s = lock(&self.session);
        s.edits.remove(edit_id);
        s.notes.push(format!(
            "The person approved and applied your proposed edit to {}. The file on disk now has your new content.",
            edit.path
        ));
        Ok(AppliedEdit {
            path: edit.path,
            new_content: edit.new_content,
        })
    }

    pub fn reject_edit(&self, edit_id: &str) -> Result<(), String> {
        let mut s = lock(&self.session);
        let p = s.edits.remove(edit_id).ok_or_else(|| GONE.to_string())?;
        s.notes.push(format!(
            "The person rejected your proposed edit to {}. The file is unchanged.",
            p.edit.path
        ));
        Ok(())
    }

    /// Remembers a proposal. A still-pending older proposal for the same file is dropped and
    /// its id returned, because two proposals for one file start from the same original.
    fn register_edit(&self, root: &Path, edit: ProposedEdit) -> (String, Option<String>) {
        let id = format!("edit-{}", self.next_edit.fetch_add(1, Ordering::SeqCst));
        let mut s = lock(&self.session);
        let older = s
            .edits
            .iter()
            .find(|(_, p)| p.edit.path == edit.path && p.root == root)
            .map(|(k, _)| k.clone());
        if let Some(k) = &older {
            s.edits.remove(k);
        }
        s.edits.insert(
            id.clone(),
            PendingEdit {
                edit,
                root: root.to_path_buf(),
            },
        );
        (id, older)
    }

    /// The exact request the next model call would send, key redacted. Nothing is sent.
    pub async fn preview(&self, ws: &Workspace, settings: &AgentSettings, message: &str) -> Value {
        let notes = lock(&self.session).notes.clone();
        let context = build_context(ws, message, &notes, provider_name(settings.provider));
        let mut messages = self.history.lock().await.clone();
        let history_len = messages.len();
        messages.push(user_turn(message, context.as_deref()));
        let tools = indie_core::toolhost::IndieToolHost::new(ws).specs();
        let request = ProviderRequest {
            system_prompt: SYSTEM_PROMPT.to_string(),
            messages,
            tools,
            max_tokens: settings.max_output_tokens,
        };
        let preview = match LocalProvider::new(&settings.local) {
            Ok(p) if settings.provider == AgentProvider::Local => p.request_preview(&request),
            Err(e) if settings.provider == AgentProvider::Local => json!({"error": e.to_string()}),
            _ => request_preview(ANTHROPIC_API_URL, &settings.model, &request),
        };
        json!({
            "request": preview,
            "context": context,
            "history_messages": history_len,
        })
    }
}

/// Project context for failure-shaped questions, plus what the person did since last time.
fn build_context(
    ws: &Workspace,
    message: &str,
    notes: &[String],
    provider: &str,
) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if !notes.is_empty() {
        parts.push(format!(
            "<user_actions>\n{}\n</user_actions>",
            notes.join("\n")
        ));
    }
    // The guide excerpts (when `[agent] guide` is on for this provider) and the failure context.
    if let Some(c) = agent_context(ws, message, provider) {
        parts.push(c);
    }
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// The provider name `agent_context` and the guide switch on.
fn provider_name(p: AgentProvider) -> &'static str {
    if p == AgentProvider::Local {
        "local"
    } else {
        "claude"
    }
}

/// Same shape as the orchestrator's user message: context block first, then the question.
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

/// Forwards orchestrator events, and turns proposed edits into `edit_proposed` events.
async fn consume(
    core: Arc<AgentCore>,
    turn: u64,
    root: PathBuf,
    mut rx: mpsc::UnboundedReceiver<AgentEvent>,
    emit: Emit,
) {
    let send = |event: Value| {
        emit(
            serde_json::to_value(AgentPayload {
                turn,
                ts_ms: now_ms(),
                event,
            })
            .unwrap_or(Value::Null),
        )
    };
    while let Some(event) = rx.recv().await {
        let terminal = matches!(
            event,
            AgentEvent::TurnComplete | AgentEvent::Cancelled | AgentEvent::Error { .. }
        );
        if terminal {
            // Free the slot before the webview hears the turn is over, so its next send
            // cannot race with us.
            core.finish_turn(turn);
        }
        let proposals: Vec<(String, ProposedEdit)> = match &event {
            AgentEvent::ToolCallResult {
                id,
                data: Some(d),
                is_error: false,
                ..
            } => extract_proposed_edits(d)
                .into_iter()
                .map(|e| (id.clone(), e))
                .collect(),
            _ => Vec::new(),
        };
        send(serde_json::to_value(&event).unwrap_or(Value::Null));
        let edits = latest_per_path(proposals.iter().map(|(_, e)| e.clone()).collect());
        for edit in edits {
            let tool_call_id = proposals
                .iter()
                .find(|(_, e)| e.path == edit.path)
                .map(|(id, _)| id.clone())
                .unwrap_or_default();
            let original = read_original(&root, &edit.path);
            let (edit_id, superseded) = core.register_edit(&root, edit.clone());
            if let Some(old) = superseded {
                send(json!({"type": "edit_superseded", "edit_id": old}));
            }
            send(json!({
                "type": "edit_proposed",
                "edit_id": edit_id,
                "tool_call_id": tool_call_id,
                "path": edit.path,
                "rationale": edit.rationale,
                "unified_diff": edit.unified_diff,
                "original": original,
                "new_content": edit.new_content,
                "is_new_file": edit.original_sha256.is_none(),
            }));
        }
    }
}

/// The file as it is on disk now (the left side of the diff). Empty for a new file.
fn read_original(root: &Path, rel: &str) -> String {
    resolve_within_root(root, rel)
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default()
}

fn status_for(
    store: &dyn KeyStore,
    env_value: Option<String>,
    settings: &AgentSettings,
) -> AgentStatus {
    // The local provider needs no key; whether the server is up is `indie agent probe`.
    let (configured, source, error) = if settings.provider == AgentProvider::Local {
        (true, None, None)
    } else {
        match indie_agent::keys::resolve_api_key_with(env_value, store) {
            Ok(Some((_key, source))) => (true, Some(source), None),
            Ok(None) => (false, None, None),
            Err(e) => (false, None, Some(e.to_string())),
        }
    };
    AgentStatus {
        configured,
        source,
        model: settings.active_model().to_string(),
        error,
    }
}

fn settings_for(ws: Option<&Workspace>) -> AgentSettings {
    crate::assistant::agent_settings(ws.and_then(|w| w.project.manifest.agent.as_ref()))
}

impl AgentCore {
    /// This tab's model when it has one, over the project's limits; else [`settings_for`].
    fn settings(&self, ws: Option<&Workspace>) -> AgentSettings {
        match lock(&self.choice).clone() {
            Some(own) => crate::assistant::resolve_settings(
                ws.and_then(|w| w.project.manifest.agent.as_ref()),
                Some(own),
            ),
            None => settings_for(ws),
        }
    }
}

// ---------------------------------------------------------------------------------------
// Tauri commands
// ---------------------------------------------------------------------------------------

async fn blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("background task failed: {e}"))?
}

async fn open_workspace(core: &Arc<AgentCore>, root: String) -> Result<Arc<Workspace>, String> {
    let core = core.clone();
    blocking(move || core.workspace_for(Path::new(&root))).await
}

/// Is a key configured, and which model would answer? Reads the keychain; returns no secret.
#[tauri::command]
pub async fn agent_status(
    agent: State<'_, AgentState>,
    root: Option<String>,
    session: Option<String>,
) -> Result<AgentStatus, String> {
    let core = agent.core(session.as_deref());
    blocking(move || {
        let ws = root.and_then(|r| core.workspace_for(Path::new(&r)).ok());
        let settings = core.settings(ws.as_deref());
        Ok(status_for(
            &KeyringStore,
            std::env::var(indie_agent::keys::API_KEY_ENV).ok(),
            &settings,
        ))
    })
    .await
}

/// Starts answering `message`. Returns the turn id; the answer streams as `indie:agent-event`.
#[tauri::command]
pub async fn agent_send(
    app: AppHandle,
    agent: State<'_, AgentState>,
    root: String,
    message: String,
    session: Option<String>,
) -> Result<u64, String> {
    if message.trim().is_empty() {
        return Err("the message is empty".into());
    }
    let core = agent.core(session.as_deref());
    let ws = open_workspace(&core, root).await?;
    let settings = core.settings(Some(&ws));
    let provider: Arc<dyn Provider> = if settings.provider == AgentProvider::Local {
        Arc::new(LocalProvider::new(&settings.local).map_err(|e| e.to_string())?)
    } else {
        let key = blocking(|| resolve_api_key(&KeyringStore).map_err(|e| e.to_string())).await?;
        let (key, _source) = key.ok_or_else(|| NO_KEY.to_string())?;
        Arc::new(ClaudeProvider::new(key, &settings.model))
    };
    let tab = session.unwrap_or_else(|| "main".into());
    let emit: Emit = Arc::new(move |mut payload| {
        // The panel routes each event to its tab.
        if let Some(o) = payload.as_object_mut() {
            o.insert("session".into(), Value::String(tab.clone()));
        }
        let _ = app.emit(AGENT_EVENT, payload);
    });
    core.start_turn(ws, provider, settings, message, emit)
}

#[tauri::command]
pub fn agent_cancel(agent: State<'_, AgentState>, session: Option<String>) -> bool {
    agent.core(session.as_deref()).cancel()
}

/// Ends the conversation. Returns the lowest turn id the new conversation can use.
#[tauri::command]
pub async fn agent_reset(
    agent: State<'_, AgentState>,
    session: Option<String>,
) -> Result<u64, String> {
    let core = agent.core(session.as_deref());
    Ok(core.reset().await)
}

/// Sets the model of one chat tab (`None`: follow the project's or the app-wide choice). A remote
/// endpoint needs `allow_remote`, as everywhere else.
#[tauri::command]
pub fn agent_set_model(
    agent: State<'_, AgentState>,
    session: String,
    choice: Option<crate::assistant::ModelChoice>,
) -> Result<(), String> {
    let section = choice.map(crate::assistant::section_for).transpose()?;
    *lock(&agent.core(Some(&session)).choice) = section;
    Ok(())
}

/// Closes a chat tab: stops its turn (and the tools it started) and forgets the conversation.
#[tauri::command]
pub fn agent_close(agent: State<'_, AgentState>, session: String) {
    if let Some(core) = lock(&agent.0).remove(&session) {
        core.cancel();
    }
}

/// The exact request the next question would send (key redacted). Sends nothing.
#[tauri::command]
pub async fn agent_preview(
    agent: State<'_, AgentState>,
    root: String,
    message: String,
    session: Option<String>,
) -> Result<Value, String> {
    let core = agent.core(session.as_deref());
    let ws = open_workspace(&core, root).await?;
    let settings = core.settings(Some(&ws));
    let shown = if message.trim().is_empty() {
        "<your next message>".to_string()
    } else {
        message
    };
    Ok(core.preview(&ws, &settings, &shown).await)
}

#[tauri::command]
pub async fn agent_apply_edit(
    agent: State<'_, AgentState>,
    edit_id: String,
    session: Option<String>,
) -> Result<AppliedEdit, String> {
    let core = agent.core(session.as_deref());
    blocking(move || core.apply_edit(&edit_id)).await
}

/// Saved chats of the project, newest first (ADR-019).
#[tauri::command]
pub async fn agent_chats(root: String) -> Result<Vec<chats::ChatSummary>, String> {
    blocking(move || chats::list(Path::new(&root)).map_err(|e| format!("{e:#}"))).await
}

/// What `agent_open_chat` returns: the chat now in `session`, or the tab that already has it.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OpenedChat {
    Opened { chat: chats::Chat },
    AlreadyOpen { session: String },
}

/// Continues saved chat `id` in tab `session`. A chat already open in another tab is not
/// opened twice (two tabs would overwrite each other's file); that tab is returned instead.
#[tauri::command]
pub async fn agent_open_chat(
    agent: State<'_, AgentState>,
    root: String,
    session: String,
    id: String,
) -> Result<OpenedChat, String> {
    let other = lock(&agent.0)
        .iter()
        .find(|(k, c)| **k != session && c.chat_id().as_deref() == Some(id.as_str()))
        .map(|(k, _)| k.clone());
    if let Some(session) = other {
        return Ok(OpenedChat::AlreadyOpen { session });
    }
    let core = agent.core(Some(&session));
    open_workspace(&core, root.clone()).await?;
    let chat =
        blocking(move || chats::load(Path::new(&root), &id).map_err(|e| format!("{e:#}"))).await?;
    core.open_chat(&chat).await?;
    Ok(OpenedChat::Opened { chat })
}

/// Deletes saved chat `id`. A tab that has it open keeps its messages but stops writing it.
#[tauri::command]
pub async fn agent_delete_chat(
    agent: State<'_, AgentState>,
    root: String,
    id: String,
) -> Result<(), String> {
    for core in lock(&agent.0).values() {
        let mut c = lock(&core.chat);
        if c.as_ref().is_some_and(|b| b.id == id) {
            *c = None;
        }
    }
    blocking(move || {
        chats::delete(Path::new(&root), &id)
            .map(|_| ())
            .map_err(|e| format!("{e:#}"))
    })
    .await
}

#[tauri::command]
pub fn agent_reject_edit(
    agent: State<'_, AgentState>,
    edit_id: String,
    session: Option<String>,
) -> Result<(), String> {
    agent.core(session.as_deref()).reject_edit(&edit_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use indie_agent::keys::{ApiKey, MemoryKeyStore};
    use indie_agent::testing::{ScriptedProvider, Step};
    use std::time::Duration;

    fn project(dir: &Path) -> Arc<Workspace> {
        indie_project::templates::create(dir, "demo", "counter").unwrap();
        // Seed the bug the acceptance run uses: the counter steps by 2.
        let rtl = dir.join("rtl/counter.v");
        let text = std::fs::read_to_string(&rtl).unwrap();
        assert!(text.contains("count + 1'b1"));
        std::fs::write(&rtl, text.replace("count + 1'b1", "count + 2'd2")).unwrap();
        Arc::new(Workspace::open(dir).unwrap())
    }

    fn collector() -> (Emit, Arc<Mutex<Vec<Value>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = seen.clone();
        (Arc::new(move |v| lock(&s).push(v)), seen)
    }

    async fn wait_for_end(seen: &Arc<Mutex<Vec<Value>>>) -> Vec<Value> {
        for _ in 0..400 {
            {
                let v = lock(seen);
                let ended = v.iter().any(|p| {
                    matches!(
                        p["event"]["type"].as_str(),
                        Some("turn_complete" | "cancelled" | "error")
                    )
                });
                if ended {
                    return v.clone();
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the turn never ended: {:?}", lock(seen));
    }

    fn types(events: &[Value]) -> Vec<String> {
        events
            .iter()
            .map(|p| p["event"]["type"].as_str().unwrap_or("?").to_string())
            .collect()
    }

    fn propose_input(new_content: &str) -> String {
        json!({"path": "rtl/counter.v", "new_content": new_content,
               "rationale": "the counter must step by one"})
        .to_string()
    }

    fn scripted_fix(new_content: &str) -> Arc<ScriptedProvider> {
        Arc::new(ScriptedProvider::new(vec![
            Step::tool_use(
                "t1",
                "read_file",
                r#"{"path":"rtl/counter.v"}"#,
                Some("Looking at the counter."),
            ),
            Step::tool_use("t2", "propose_edit", &propose_input(new_content), None),
            Step::text("I proposed a fix."),
            // The answer to the check that follows an unsimulated change.
            Step::text("The fix is not applied yet, so it is not tested."),
        ]))
    }

    fn first_edit_id(events: &[Value]) -> String {
        events
            .iter()
            .find(|p| p["event"]["type"] == "edit_proposed")
            .unwrap()["event"]["edit_id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    #[tokio::test]
    async fn a_turn_streams_tool_calls_and_a_reviewable_edit_that_applies_once() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        project(&dir);
        let before = std::fs::read_to_string(dir.join("rtl/counter.v")).unwrap();
        let (emit, seen) = collector();
        let core = Arc::new(AgentCore::default());
        // The commands always go through workspace_for, which caches the project.
        let ws = core.workspace_for(&dir).unwrap();

        let provider = scripted_fix(&before.replace("count + 2'd2", "count + 1'b1"));
        let turn = core
            .start_turn(
                ws,
                provider.clone(),
                AgentSettings::default(),
                "why does the sim fail?".into(),
                emit,
            )
            .unwrap();
        let events = wait_for_end(&seen).await;
        assert!(events.iter().all(|p| p["turn"] == turn));
        assert!(events.iter().all(|p| p["ts_ms"].as_u64().unwrap() > 0));
        let t = types(&events);
        for expected in [
            "text_delta",
            "tool_call_started",
            "tool_call_result",
            "edit_proposed",
            "turn_complete",
        ] {
            assert!(t.contains(&expected.to_string()), "{expected} in {t:?}");
        }
        assert_eq!(t.last().unwrap(), "turn_complete");

        // The edit carries what the diff editor needs, and nothing was written yet.
        let proposed = events
            .iter()
            .find(|p| p["event"]["type"] == "edit_proposed")
            .unwrap()["event"]
            .clone();
        assert_eq!(proposed["tool_call_id"], "t2");
        assert_eq!(proposed["original"], before.as_str());
        assert!(proposed["unified_diff"].as_str().unwrap().contains('+'));
        assert_eq!(proposed["is_new_file"], false);
        assert_eq!(
            std::fs::read_to_string(dir.join("rtl/counter.v")).unwrap(),
            before,
            "a proposal must not change the file"
        );
        // The slot is free again once the turn is over.
        assert!(lock(&core.session).running.is_none());

        let id = proposed["edit_id"].as_str().unwrap().to_string();
        let applied = core.apply_edit(&id).unwrap();
        assert_eq!(applied.path, "rtl/counter.v");
        let after = std::fs::read_to_string(dir.join("rtl/counter.v")).unwrap();
        assert!(after.contains("count + 1'b1") && !after.contains("2'd2"));
        assert_eq!(after, applied.new_content);
        // Applying twice is refused: the proposal is spent.
        assert!(core.apply_edit(&id).unwrap_err().contains("no longer"));

        // The next question tells the model what the person did.
        let (emit2, seen2) = collector();
        let provider2 = Arc::new(ScriptedProvider::new(vec![Step::text("ok")]));
        let ws2 = core.workspace_for(&dir).unwrap();
        core.start_turn(
            ws2,
            provider2.clone(),
            AgentSettings::default(),
            "now run the sim".into(),
            emit2,
        )
        .unwrap();
        wait_for_end(&seen2).await;
        let req = &provider2.requests()[0];
        let text = serde_json::to_string(req.messages.last().unwrap()).unwrap();
        assert!(text.contains("approved and applied"), "{text}");
        assert!(text.contains("rtl/counter.v"));
        // History carried over: the earlier turn plus this question.
        assert!(req.messages.len() > 2);
    }

    #[tokio::test]
    async fn a_stale_proposal_is_refused_with_the_core_message_and_stays_pending() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        let ws = project(&dir);
        let (emit, seen) = collector();
        let core = Arc::new(AgentCore::default());
        core.start_turn(
            ws,
            scripted_fix("module counter; endmodule\n"),
            AgentSettings::default(),
            "fix it".into(),
            emit,
        )
        .unwrap();
        let id = first_edit_id(&wait_for_end(&seen).await);

        // The person edits the file by hand before approving.
        std::fs::write(dir.join("rtl/counter.v"), "// edited by hand\n").unwrap();
        let err = core.apply_edit(&id).unwrap_err();
        assert!(err.contains("changed since the edit was proposed"), "{err}");
        assert_eq!(
            std::fs::read_to_string(dir.join("rtl/counter.v")).unwrap(),
            "// edited by hand\n"
        );
        // It can still be dismissed.
        core.reject_edit(&id).unwrap();
        assert!(core.reject_edit(&id).is_err());
    }

    #[tokio::test]
    async fn a_newer_proposal_for_the_same_file_supersedes_the_older_one() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        let ws = project(&dir);
        let (emit, seen) = collector();
        let core = Arc::new(AgentCore::default());
        let provider = Arc::new(ScriptedProvider::new(vec![
            Step::tool_use("a", "propose_edit", &propose_input("// one\n"), None),
            Step::tool_use("b", "propose_edit", &propose_input("// two\n"), None),
            Step::text("done"),
        ]));
        core.start_turn(ws, provider, AgentSettings::default(), "fix".into(), emit)
            .unwrap();
        let events = wait_for_end(&seen).await;
        let proposals: Vec<&Value> = events
            .iter()
            .filter(|p| p["event"]["type"] == "edit_proposed")
            .collect();
        assert_eq!(proposals.len(), 2);
        let first = proposals[0]["event"]["edit_id"].as_str().unwrap();
        let second = proposals[1]["event"]["edit_id"].as_str().unwrap();
        assert!(
            events
                .iter()
                .any(|p| p["event"]["type"] == "edit_superseded" && p["event"]["edit_id"] == first)
        );
        assert!(core.apply_edit(first).unwrap_err().contains("no longer"));
        core.apply_edit(second).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("rtl/counter.v")).unwrap(),
            "// two\n"
        );
    }

    #[tokio::test]
    async fn only_one_turn_runs_at_a_time_and_cancel_ends_it() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project(&tmp.path().join("p"));
        let (emit, seen) = collector();
        let core = Arc::new(AgentCore::default());
        core.start_turn(
            ws.clone(),
            Arc::new(ScriptedProvider::new(vec![Step::hang()])),
            AgentSettings::default(),
            "hello".into(),
            emit.clone(),
        )
        .unwrap();
        let busy = core
            .start_turn(
                ws,
                Arc::new(ScriptedProvider::new(vec![Step::text("x")])),
                AgentSettings::default(),
                "again".into(),
                emit,
            )
            .unwrap_err();
        assert!(busy.contains("still answering"));
        assert!(core.cancel());
        let events = wait_for_end(&seen).await;
        assert_eq!(types(&events).last().unwrap(), "cancelled");
        assert!(!core.cancel(), "nothing left to cancel");
    }

    #[tokio::test]
    async fn reset_forgets_history_and_proposals() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project(&tmp.path().join("p"));
        let (emit, seen) = collector();
        let core = Arc::new(AgentCore::default());
        core.start_turn(
            ws,
            scripted_fix("// x\n"),
            AgentSettings::default(),
            "fix".into(),
            emit,
        )
        .unwrap();
        let id = first_edit_id(&wait_for_end(&seen).await);
        let min_turn = core.reset().await;
        assert!(min_turn >= 2);
        assert!(core.history.lock().await.is_empty());
        assert!(core.apply_edit(&id).unwrap_err().contains("no longer"));
    }

    /// Runs one scripted turn to its end, including the save after it.
    async fn turn(core: &Arc<AgentCore>, ws: &Arc<Workspace>, step: Step, message: &str) {
        let (emit, seen) = collector();
        core.start_turn(
            ws.clone(),
            Arc::new(ScriptedProvider::new(vec![step])),
            AgentSettings::default(),
            message.into(),
            emit,
        )
        .unwrap();
        wait_for_end(&seen).await;
        for _ in 0..200 {
            if lock(&core.session).running.is_none() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the turn did not finish");
    }

    #[tokio::test]
    async fn completed_turns_are_saved_clear_starts_a_new_chat_and_a_saved_chat_continues() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        let ws = project(&dir);
        let core = Arc::new(AgentCore::default());

        // A failed turn leaves no trace, so nothing is saved.
        turn(&core, &ws, Step::error("boom"), "lost").await;
        assert!(chats::list(&dir).unwrap().is_empty());

        turn(&core, &ws, Step::text("one"), "first question").await;
        turn(&core, &ws, Step::text("two"), "second question").await;
        let list = chats::list(&dir).unwrap();
        assert_eq!(list.len(), 1, "both turns go to one chat");
        assert_eq!(list[0].title, "first question");
        assert_eq!(list[0].messages, 4);
        let first = list[0].id.clone();
        assert!(dir.join(".indie/chats/.gitignore").is_file());

        // Clear keeps the saved chat and the next turn starts another.
        core.reset().await;
        turn(&core, &ws, Step::text("three"), "new topic").await;
        let list = chats::list(&dir).unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.iter().any(|c| c.id == first && c.messages == 4));

        // Another tab continues the first chat with the model's memory, writing the same file.
        let other = Arc::new(AgentCore::default());
        other.workspace_for(&dir).unwrap();
        other
            .open_chat(&chats::load(&dir, &first).unwrap())
            .await
            .unwrap();
        assert_eq!(other.history.lock().await.len(), 4);
        turn(&other, &ws, Step::text("four"), "and then?").await;
        assert_eq!(chats::load(&dir, &first).unwrap().messages.len(), 6);
        assert_eq!(chats::list(&dir).unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_failing_provider_reports_an_error_event_and_frees_the_slot() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project(&tmp.path().join("p"));
        let (emit, seen) = collector();
        let core = Arc::new(AgentCore::default());
        core.start_turn(
            ws.clone(),
            Arc::new(ScriptedProvider::new(vec![Step::error("boom")])),
            AgentSettings::default(),
            "hi".into(),
            emit,
        )
        .unwrap();
        let events = wait_for_end(&seen).await;
        let last = events.last().unwrap();
        assert_eq!(last["event"]["type"], "error");
        assert!(last["event"]["message"].as_str().unwrap().contains("boom"));
        // Free again, so the person can retry.
        let (emit, seen) = collector();
        core.start_turn(
            ws,
            Arc::new(ScriptedProvider::new(vec![Step::text("fine")])),
            AgentSettings::default(),
            "hi".into(),
            emit,
        )
        .unwrap();
        assert_eq!(
            types(&wait_for_end(&seen).await).last().unwrap(),
            "turn_complete"
        );
    }

    #[tokio::test]
    async fn the_preview_shows_the_request_with_a_redacted_key_and_the_context() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project(&tmp.path().join("p"));
        let core = Arc::new(AgentCore::default());
        let v = core
            .preview(&ws, &AgentSettings::default(), "why does it fail?")
            .await;
        assert_eq!(v["request"]["headers"]["x-api-key"], "<redacted>");
        assert_eq!(v["request"]["method"], "POST");
        assert!(v["request"]["body"]["tools"].as_array().unwrap().len() >= 9);
        assert_eq!(v["history_messages"], 0);
        assert!(
            v["request"]["body"]
                .to_string()
                .contains("why does it fail?")
        );
    }

    #[test]
    fn status_reports_where_a_key_comes_from_and_never_the_key() {
        let settings = AgentSettings::default();
        let store = MemoryKeyStore::new();
        let none = status_for(&store, None, &settings);
        assert!(!none.configured && none.source.is_none());

        store.set(&ApiKey::new("sk-ant-SECRET-1")).unwrap();
        let kc = status_for(&store, None, &settings);
        assert!(kc.configured);
        assert_eq!(kc.source, Some(KeySource::Keychain));
        let env = status_for(&store, Some("sk-ant-SECRET-2".into()), &settings);
        assert_eq!(env.source, Some(KeySource::Environment));
        for s in [&kc, &env] {
            let json = serde_json::to_string(s).unwrap();
            assert!(!json.contains("SECRET"), "{json}");
        }
    }

    fn payload(ts_ms: u64, event: AgentEvent) -> Value {
        serde_json::to_value(AgentPayload {
            turn: 1,
            ts_ms,
            event: serde_json::to_value(event).unwrap(),
        })
        .unwrap()
    }

    /// Same drift guard as `ipc_tests`: the webview parses exactly these files.
    /// Regenerate with `UPDATE_FIXTURES=1 cargo test -p indie-app agent_fixtures`.
    #[test]
    fn agent_fixtures_match_what_the_webview_parses() {
        let mut samples: Vec<(&str, Value)> = vec![
            (
                "status_configured",
                serde_json::to_value(AgentStatus {
                    configured: true,
                    source: Some(KeySource::Environment),
                    model: "claude-sonnet-5-5".into(),
                    error: None,
                })
                .unwrap(),
            ),
            (
                "status_missing",
                serde_json::to_value(AgentStatus {
                    configured: false,
                    source: None,
                    model: "claude-sonnet-5-5".into(),
                    error: None,
                })
                .unwrap(),
            ),
            (
                "applied",
                serde_json::to_value(AppliedEdit {
                    path: "rtl/counter.v".into(),
                    new_content: "module counter;\n".into(),
                })
                .unwrap(),
            ),
        ];
        samples.extend([
            (
                "event_text",
                payload(1000, AgentEvent::TextDelta { text: "Hi".into() }),
            ),
            (
                "event_tool_started",
                payload(
                    1100,
                    AgentEvent::ToolCallStarted {
                        id: "t1".into(),
                        name: "read_file".into(),
                        input: json!({"path": "rtl/counter.v"}),
                    },
                ),
            ),
            (
                "event_tool_result",
                payload(
                    1350,
                    AgentEvent::ToolCallResult {
                        id: "t1".into(),
                        name: "read_file".into(),
                        output: "module counter;".into(),
                        is_error: false,
                        data: Some(json!({"sha256": "abc"})),
                    },
                ),
            ),
            (
                "event_usage",
                payload(
                    1400,
                    AgentEvent::Usage {
                        usage: indie_agent::Usage {
                            input_tokens: Some(10),
                            output_tokens: Some(5),
                            cache_creation_input_tokens: None,
                            cache_read_input_tokens: Some(3),
                        },
                    },
                ),
            ),
            (
                "event_notice",
                payload(
                    1500,
                    AgentEvent::Notice {
                        message: "cut off".into(),
                    },
                ),
            ),
            ("event_complete", payload(1600, AgentEvent::TurnComplete)),
            ("event_cancelled", payload(1600, AgentEvent::Cancelled)),
            (
                "event_error",
                payload(
                    1600,
                    AgentEvent::Error {
                        message: "boom".into(),
                    },
                ),
            ),
            (
                "event_edit_proposed",
                json!({"turn": 1, "ts_ms": 1700, "event": {
                    "type": "edit_proposed", "edit_id": "edit-1", "tool_call_id": "t2",
                    "path": "rtl/counter.v", "rationale": "step by one",
                    "unified_diff": "--- a/rtl/counter.v\n+++ b/rtl/counter.v\n",
                    "original": "count + 2'd2\n", "new_content": "count + 1'b1\n",
                    "is_new_file": false}}),
            ),
            (
                "event_edit_superseded",
                json!({"turn": 1, "ts_ms": 1800, "event": {
                    "type": "edit_superseded", "edit_id": "edit-1"}}),
            ),
            (
                "event_guide_sources",
                json!({"turn": 1, "ts_ms": 100, "event": {
                    "type": "guide_sources", "sources": [{
                        "text": "`indie sim` runs the testbench with Icarus.",
                        "source": "reference/cli.md", "heading": "indie sim",
                        "url_or_path": "reference/cli.md#indie-sim", "score": 7.5}]}}),
            ),
        ]);
        // A saved chat (ADR-019): built from real `Message`s, as `save_chat` writes them.
        use indie_agent::ContentBlock as B;
        let messages: Vec<Value> = [
            Message::user(vec![
                B::Text { text: "<project_context>
sim failed
</project_context>".into() },
                B::Text { text: "Why does sim fail?".into() },
            ]),
            Message::assistant(vec![
                B::Text { text: "Let me look.".into() },
                B::ToolUse { id: "t1".into(), name: "read_file".into(), input: json!({"path": "rtl/counter.v"}) },
                B::ToolUse { id: "t2".into(), name: "propose_edit".into(), input: json!({"path": "rtl/counter.v", "content": "x", "rationale": "Step by one"}) },
            ]),
            Message::user(vec![
                B::ToolResult { tool_use_id: "t1".into(), content: "module counter".into(), is_error: None },
                B::ToolResult { tool_use_id: "t2".into(), content: "proposed".into(), is_error: Some(true) },
            ]),
            Message::assistant(vec![B::Text { text: "The counter steps by 2.".into() }]),
        ]
        .iter()
        .map(|m| serde_json::to_value(m).unwrap())
        .collect();
        let mut chat = chats::record(
            "chat-1765000000000-ab12",
            Some(1_765_000_000_000),
            "qwen2.5-coder:3b",
            messages,
        );
        chat.updated_ms = 1_765_000_100_000;
        samples.extend([
            (
                "chats",
                serde_json::to_value(vec![chats::ChatSummary {
                    id: chat.id.clone(),
                    title: chat.title.clone(),
                    created_ms: chat.created_ms,
                    updated_ms: chat.updated_ms,
                    model: chat.model.clone(),
                    messages: chat.messages.len(),
                }])
                .unwrap(),
            ),
            (
                "chat_opened",
                serde_json::to_value(OpenedChat::Opened { chat }).unwrap(),
            ),
            (
                "chat_already_open",
                serde_json::to_value(OpenedChat::AlreadyOpen {
                    session: "chat-2".into(),
                })
                .unwrap(),
            ),
        ]);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/features/agent/fixtures");
        for (name, value) in samples {
            let path = dir.join(format!("{name}.json"));
            if std::env::var_os("UPDATE_FIXTURES").is_some() {
                std::fs::create_dir_all(&dir).unwrap();
                let mut text = serde_json::to_string_pretty(&value).unwrap();
                text.push('\n');
                std::fs::write(&path, text).unwrap();
                continue;
            }
            let expected: Value = serde_json::from_str(
                &std::fs::read_to_string(&path)
                    .unwrap_or_else(|e| panic!("missing fixture {}: {e}", path.display())),
            )
            .unwrap();
            assert_eq!(expected, value, "fixture {name} drifted; UPDATE_FIXTURES=1");
        }
    }

    /// Acceptance, offline: the seeded `count + 2'd2` bug, a scripted provider that proposes
    /// the fix, an approval, and then a real simulation.
    #[tokio::test]
    #[ignore = "needs iverilog + vvp"]
    async fn seeded_bug_is_fixed_by_an_approved_edit_and_sim_then_passes() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        let ws = project(&dir);
        let broken = ws.sim(CancelToken::new(), &|_| {}).unwrap();
        assert!(!broken.ok, "the seeded bug should fail the testbench");

        let (emit, seen) = collector();
        let core = Arc::new(AgentCore::default());
        let fixed = std::fs::read_to_string(dir.join("rtl/counter.v"))
            .unwrap()
            .replace("count + 2'd2", "count + 1'b1");
        core.start_turn(
            ws.clone(),
            scripted_fix(&fixed),
            AgentSettings::default(),
            "why does sim fail?".into(),
            emit,
        )
        .unwrap();
        let id = first_edit_id(&wait_for_end(&seen).await);
        core.apply_edit(&id).unwrap();
        let fixed_run = ws.sim(CancelToken::new(), &|_| {}).unwrap();
        assert!(fixed_run.ok, "{}", fixed_run.summary);
    }
}
