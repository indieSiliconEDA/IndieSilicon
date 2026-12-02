//! The language-server bridge: spawns slang-server through a backend, frames and translates
//! JSON-RPC both ways, restarts it when it crashes, and shuts it down on drop or cancel.
//!
//! Messages cross the bridge as `serde_json::Value`s. Clients (the editor, `indie lsp`) see
//! only host paths and URIs; the server sees only its own.

use std::collections::{HashSet, VecDeque};
use std::io::{BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use indie_core::Workspace;
use indie_exec::{Backend, CancelToken, ExecError};
use serde::Serialize;
use serde_json::{Value, json};

use crate::config::{self, ConfigError, ConfigOutcome};
use crate::docs::OpenDocs;
use crate::framing::{self, FrameError};
use crate::translate::Translator;

/// The tool name the toolchain resolves.
pub const SERVER_TOOL: &str = "slang-server";

const INTERNAL_INIT_ID: &str = "indie-restart-initialize";
const INTERNAL_SHUTDOWN_ID: &str = "indie-shutdown";
const STDERR_TAIL_LINES: usize = 200;

#[derive(Debug, thiserror::Error)]
pub enum LspError {
    #[error(transparent)]
    Exec(#[from] ExecError),
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error("failed to start {program}: {source}")]
    Spawn {
        program: String,
        source: std::io::Error,
    },
    #[error("the language server has stopped")]
    Closed,
}

/// Where the bridge is in its life.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "detail", rename_all = "snake_case")]
pub enum BridgeState {
    Running,
    /// The server crashed and is being started again; requests get an error meanwhile.
    Restarting,
    /// Shut down cleanly or cancelled.
    Stopped,
    /// Crashed more often than the restart budget allows.
    Failed(String),
}

/// A server program as the backend runs it.
#[derive(Debug, Clone)]
pub struct ServerSpec {
    pub backend: Arc<dyn Backend>,
    /// Program path inside the backend.
    pub program: String,
    /// Arguments, already in backend form.
    pub args: Vec<String>,
    /// Working directory inside the backend: the project root.
    pub cwd: String,
}

type StderrSink = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Clone)]
pub struct BridgeOptions {
    /// Restarts allowed in a row before the bridge gives up.
    pub max_restarts: u32,
    /// A server that stays up this long gets its restart budget back.
    pub stable_after: Duration,
    /// Delay before restart attempt `n` is `restart_backoff * n`.
    pub restart_backoff: Duration,
    /// How long a server gets to exit after `shutdown`/`exit` before it is killed.
    pub shutdown_grace: Duration,
    /// Write `.slang/local/*` from `indie.toml` before starting ([`LspBridge::start`] only).
    pub write_config: bool,
    /// Kills the server and closes the bridge when triggered.
    pub cancel: CancelToken,
    /// Receives each line the server writes to stderr.
    pub stderr_sink: Option<StderrSink>,
}

impl Default for BridgeOptions {
    fn default() -> Self {
        Self {
            max_restarts: 3,
            stable_after: Duration::from_secs(60),
            restart_backoff: Duration::from_millis(200),
            shutdown_grace: Duration::from_secs(3),
            write_config: true,
            cancel: CancelToken::new(),
            stderr_sink: None,
        }
    }
}

impl std::fmt::Debug for BridgeOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BridgeOptions")
            .field("max_restarts", &self.max_restarts)
            .field("stable_after", &self.stable_after)
            .finish_non_exhaustive()
    }
}

struct ServerHandle {
    child: Arc<Mutex<Child>>,
    /// Frames to write to the server's stdin. Dropping it closes stdin.
    tx: Sender<Vec<u8>>,
}

struct Inner {
    server: Option<ServerHandle>,
    state: BridgeState,
    /// The server has been initialized (and replayed after a restart).
    ready: bool,
    /// The client asked for shutdown, the bridge is being dropped, or it was cancelled.
    shutting_down: bool,
    sent_shutdown: bool,
    sent_exit: bool,
    init_request: Option<Value>,
    initialized: Option<Value>,
    docs: OpenDocs,
    /// Client request ids waiting for an answer, as JSON text.
    pending: HashSet<String>,
    restarts: u32,
    budget_used: u32,
    started_at: Instant,
    out: Option<Sender<Value>>,
}

struct Shared {
    spec: ServerSpec,
    opts: BridgeOptions,
    translator: Translator,
    inner: Mutex<Inner>,
    closed: Condvar,
    stderr_tail: Mutex<VecDeque<String>>,
    stop_monitor: AtomicBool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A running slang-server with host-side paths. See the module docs.
pub struct LspBridge {
    shared: Arc<Shared>,
    rx: Mutex<Receiver<Value>>,
    config: Option<ConfigOutcome>,
}

impl LspBridge {
    /// Resolves `slang-server` through the workspace toolchain, writes its configuration
    /// from `indie.toml`, and starts it.
    pub fn start(ws: &Workspace) -> Result<Self, LspError> {
        Self::start_with(ws, BridgeOptions::default())
    }

    pub fn start_with(ws: &Workspace, opts: BridgeOptions) -> Result<Self, LspError> {
        let tool = ws.toolchain.resolve(SERVER_TOOL)?;
        let outcome = if opts.write_config {
            Some(config::write_config(&ws.project)?)
        } else {
            None
        };
        let cwd = tool.backend.to_backend_cwd(ws.project.root())?;
        let spec = ServerSpec {
            backend: tool.backend.clone(),
            program: tool.program.clone(),
            args: Vec::new(),
            cwd,
        };
        let mut bridge = Self::spawn(spec, opts)?;
        bridge.config = outcome;
        Ok(bridge)
    }

    /// Starts an arbitrary server program. [`LspBridge::start`] is this plus tool
    /// resolution; tests use it with a scripted server.
    pub fn spawn(spec: ServerSpec, opts: BridgeOptions) -> Result<Self, LspError> {
        let (out_tx, out_rx) = mpsc::channel();
        let translator = Translator::for_backend(spec.backend.clone());
        let shared = Arc::new(Shared {
            spec,
            opts,
            translator,
            inner: Mutex::new(Inner {
                server: None,
                state: BridgeState::Running,
                ready: true,
                shutting_down: false,
                sent_shutdown: false,
                sent_exit: false,
                init_request: None,
                initialized: None,
                docs: OpenDocs::default(),
                pending: HashSet::new(),
                restarts: 0,
                budget_used: 0,
                started_at: Instant::now(),
                out: Some(out_tx),
            }),
            closed: Condvar::new(),
            stderr_tail: Mutex::new(VecDeque::new()),
            stop_monitor: AtomicBool::new(false),
        });
        let parts = spawn_process(&shared.spec)?;
        {
            let mut inner = shared.lock();
            install(&shared, &mut inner, parts);
        }
        let monitor = shared.clone();
        thread::spawn(move || monitor_cancel(&monitor));
        Ok(Self {
            shared,
            rx: Mutex::new(out_rx),
            config: None,
        })
    }

    /// What happened to `.slang/local/*` when starting (None when not written).
    pub fn config_outcome(&self) -> Option<&ConfigOutcome> {
        self.config.as_ref()
    }

    /// Sends a client message (host paths) to the server.
    pub fn send(&self, msg: Value) -> Result<(), LspError> {
        let mut msg = msg;
        let mut inner = self.shared.lock();
        if matches!(inner.state, BridgeState::Stopped | BridgeState::Failed(_)) {
            return Err(LspError::Closed);
        }
        let method = msg.get("method").and_then(Value::as_str).map(str::to_owned);
        let id = msg.get("id").cloned();
        match (method.as_deref(), &id) {
            (Some("initialize"), Some(_)) => inner.init_request = Some(msg.clone()),
            (Some("initialized"), None) => inner.initialized = Some(msg.clone()),
            (Some("shutdown"), Some(_)) => {
                inner.shutting_down = true;
                inner.sent_shutdown = true;
            }
            (Some("exit"), None) => {
                inner.shutting_down = true;
                inner.sent_exit = true;
            }
            _ => {}
        }
        inner.docs.observe(&msg);
        if method.is_some()
            && let Some(id) = &id
        {
            if !inner.ready {
                let reply = error_response(id, -32002, "slang-server is restarting; try again");
                if let Some(out) = &inner.out {
                    let _ = out.send(reply);
                }
                return Ok(());
            }
            inner.pending.insert(id.to_string());
        }
        if !inner.ready {
            return Ok(()); // tracked in `docs`; the replay after the restart covers it
        }
        self.shared.translator.client_to_server(&mut msg);
        match &inner.server {
            Some(s) => {
                s.tx.send(framing::encode(&msg))
                    .map_err(|_| LspError::Closed)
            }
            None => Err(LspError::Closed),
        }
    }

    /// Next message for the client, blocking. `None` once the bridge has closed.
    pub fn recv(&self) -> Option<Value> {
        self.rx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .recv()
            .ok()
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Result<Value, RecvTimeoutError> {
        self.rx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .recv_timeout(timeout)
    }

    pub fn state(&self) -> BridgeState {
        self.shared.lock().state.clone()
    }

    /// How many times the server has been restarted after a crash.
    pub fn restarts(&self) -> u32 {
        self.shared.lock().restarts
    }

    /// The last lines the server wrote to stderr.
    pub fn stderr_tail(&self) -> Vec<String> {
        self.shared
            .stderr_tail
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect()
    }

    /// Asks the server to shut down, waits for it, and kills it after the grace period.
    /// Also what dropping the bridge does.
    pub fn shutdown(&self) {
        {
            let mut inner = self.shared.lock();
            inner.shutting_down = true;
            if inner.ready
                && let Some(server) = &inner.server
            {
                if !inner.sent_shutdown {
                    let req =
                        json!({"jsonrpc": "2.0", "id": INTERNAL_SHUTDOWN_ID, "method": "shutdown"});
                    let _ = server.tx.send(framing::encode(&req));
                }
                if !inner.sent_exit {
                    let exit = json!({"jsonrpc": "2.0", "method": "exit"});
                    let _ = server.tx.send(framing::encode(&exit));
                }
                inner.sent_shutdown = true;
                inner.sent_exit = true;
            }
        }
        let deadline = Instant::now() + self.shared.opts.shutdown_grace + Duration::from_secs(1);
        let mut inner = self.shared.lock();
        while !matches!(inner.state, BridgeState::Stopped | BridgeState::Failed(_)) {
            let now = Instant::now();
            if now >= deadline {
                if let Some(s) = &inner.server {
                    kill_tree(&s.child);
                }
                break;
            }
            inner = self
                .shared
                .closed
                .wait_timeout(inner, deadline - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        drop(inner);
        self.shared.stop_monitor.store(true, Ordering::SeqCst);
    }
}

impl Drop for LspBridge {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct Spawned {
    child: Child,
    stdin: ChildStdin,
    stdout: std::process::ChildStdout,
    stderr: std::process::ChildStderr,
}

fn spawn_process(spec: &ServerSpec) -> Result<Spawned, LspError> {
    let mut cmd: Command = spec.backend.command(&spec.program, &spec.args, &spec.cwd);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    prepare_for_tree_kill(&mut cmd);
    let mut child = cmd.spawn().map_err(|source| LspError::Spawn {
        program: spec.program.clone(),
        source,
    })?;
    Ok(Spawned {
        stdin: child.stdin.take().expect("stdin piped"),
        stdout: child.stdout.take().expect("stdout piped"),
        stderr: child.stderr.take().expect("stderr piped"),
        child,
    })
}

/// Starts the reader, writer and stderr threads for a freshly spawned server and makes it
/// the current one. Called with the lock held.
fn install(shared: &Arc<Shared>, inner: &mut Inner, parts: Spawned) {
    let Spawned {
        child,
        stdin,
        stdout,
        stderr,
    } = parts;
    let child = Arc::new(Mutex::new(child));
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    thread::spawn(move || {
        let mut stdin = stdin;
        while let Ok(frame) = rx.recv() {
            if stdin.write_all(&frame).and_then(|_| stdin.flush()).is_err() {
                break;
            }
        }
    });
    let s = shared.clone();
    thread::spawn(move || drain_stderr(&s, stderr));
    inner.server = Some(ServerHandle {
        child: child.clone(),
        tx,
    });
    inner.started_at = Instant::now();
    let s = shared.clone();
    thread::spawn(move || {
        read_server(&s, stdout);
        on_server_exit(&s, child);
    });
}

fn drain_stderr(shared: &Shared, stderr: std::process::ChildStderr) {
    use std::io::BufRead;
    let mut r = BufReader::new(stderr);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match r.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let line = String::from_utf8_lossy(&buf);
                let line = line.trim_end_matches(['\r', '\n']);
                if !shared.spec.backend.keep_stderr_line(line) {
                    continue;
                }
                if let Some(sink) = &shared.opts.stderr_sink {
                    sink(line);
                }
                let mut tail = shared.stderr_tail.lock().unwrap_or_else(|e| e.into_inner());
                if tail.len() >= STDERR_TAIL_LINES {
                    tail.pop_front();
                }
                tail.push_back(line.to_string());
            }
        }
    }
}

/// Pumps server messages to the client until the server's stdout closes.
fn read_server(shared: &Arc<Shared>, stdout: std::process::ChildStdout) {
    let mut r = BufReader::new(stdout);
    loop {
        let mut msg = match framing::read_message(&mut r) {
            Ok(Some(m)) => m,
            Ok(None) => return,
            Err(FrameError::Json(_)) => continue, // one bad body must not kill the session
            Err(_) => return,
        };
        let is_response = msg.get("method").is_none() && msg.get("id").is_some();
        if is_response {
            let id = msg["id"].clone();
            if id == INTERNAL_INIT_ID {
                finish_restart(shared);
                continue;
            }
            if id == INTERNAL_SHUTDOWN_ID {
                continue;
            }
            shared.lock().pending.remove(&id.to_string());
        }
        shared.translator.server_to_client(&mut msg);
        let inner = shared.lock();
        match &inner.out {
            Some(out) => {
                if out.send(msg).is_err() {
                    return;
                }
            }
            None => return,
        }
    }
}

/// The new server answered `initialize`: finish the handshake and reopen the documents.
fn finish_restart(shared: &Arc<Shared>) {
    let mut inner = shared.lock();
    if inner.shutting_down {
        return;
    }
    let mut replay: Vec<Value> = Vec::new();
    replay.extend(inner.initialized.clone());
    replay.extend(inner.docs.did_open_messages());
    if let Some(server) = &inner.server {
        for mut m in replay {
            shared.translator.client_to_server(&mut m);
            let _ = server.tx.send(framing::encode(&m));
        }
    }
    inner.ready = true;
    inner.state = BridgeState::Running;
    let n = inner.restarts;
    notify(
        &inner,
        3,
        &format!("slang-server restarted after a crash (restart {n})"),
    );
}

/// Runs on the reader thread after the server's stdout closed.
fn on_server_exit(shared: &Arc<Shared>, child: Arc<Mutex<Child>>) {
    let status = reap(&child, shared.opts.shutdown_grace);
    let mut attempt_failure: Option<String> = None;
    loop {
        let mut inner = shared.lock();
        if inner.shutting_down || shared.opts.cancel.is_cancelled() {
            fail_pending(&mut inner, "the language server was shut down");
            close(shared, inner, BridgeState::Stopped);
            return;
        }
        // The server died on its own.
        if attempt_failure.is_none() {
            fail_pending(&mut inner, "slang-server crashed");
            if inner.started_at.elapsed() >= shared.opts.stable_after {
                inner.budget_used = 0;
            }
        }
        if inner.budget_used >= shared.opts.max_restarts {
            let mut why = format!(
                "slang-server keeps crashing (last exit: {}); gave up after {} restarts",
                status.map_or("unknown".to_string(), |c| c.to_string()),
                inner.restarts
            );
            if let Some(f) = attempt_failure {
                why = format!("{why}; last start failed: {f}");
            }
            if let Some(last) = shared
                .stderr_tail
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .back()
            {
                why = format!("{why}; last stderr: {last}");
            }
            notify(&inner, 1, &why);
            close(shared, inner, BridgeState::Failed(why));
            return;
        }
        inner.budget_used += 1;
        inner.restarts += 1;
        inner.ready = false;
        inner.server = None;
        inner.state = BridgeState::Restarting;
        let attempt = inner.budget_used;
        drop(inner);

        if !sleep_unless_stopped(shared, shared.opts.restart_backoff * attempt) {
            continue; // loop head sees the stop request
        }
        match spawn_process(&shared.spec) {
            Ok(parts) => {
                let mut inner = shared.lock();
                if inner.shutting_down {
                    drop(inner);
                    let mut p = parts;
                    let _ = p.child.kill();
                    continue;
                }
                install(shared, &mut inner, parts);
                match inner.init_request.clone() {
                    None => {
                        inner.ready = true;
                        inner.state = BridgeState::Running;
                    }
                    Some(mut init) => {
                        init["id"] = json!(INTERNAL_INIT_ID);
                        shared.translator.client_to_server(&mut init);
                        if let Some(s) = &inner.server {
                            let _ = s.tx.send(framing::encode(&init));
                        }
                    }
                }
                return; // the new reader thread takes over
            }
            Err(e) => attempt_failure = Some(e.to_string()),
        }
    }
}

fn sleep_unless_stopped(shared: &Shared, total: Duration) -> bool {
    let end = Instant::now() + total;
    while Instant::now() < end {
        if shared.opts.cancel.is_cancelled() || shared.lock().shutting_down {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
    true
}

fn fail_pending(inner: &mut Inner, why: &str) {
    let ids: Vec<String> = inner.pending.drain().collect();
    if let Some(out) = &inner.out {
        for id in ids {
            if let Ok(id) = serde_json::from_str::<Value>(&id) {
                let _ = out.send(error_response(&id, -32603, why));
            }
        }
    }
}

fn error_response(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// Tells the client with `window/showMessage` (type 1 error, 2 warning, 3 info).
fn notify(inner: &Inner, kind: u8, message: &str) {
    if let Some(out) = &inner.out {
        let _ = out.send(json!({"jsonrpc": "2.0", "method": "window/showMessage",
            "params": {"type": kind, "message": message}}));
    }
}

fn close(shared: &Shared, mut inner: MutexGuard<'_, Inner>, state: BridgeState) {
    inner.state = state;
    inner.ready = false;
    inner.server = None;
    inner.out = None; // wakes a blocked `recv`
    drop(inner);
    shared.closed.notify_all();
}

/// Waits for the process to exit; kills it when it ignores the grace period.
fn reap(child: &Arc<Mutex<Child>>, grace: Duration) -> Option<i32> {
    let deadline = Instant::now() + grace;
    loop {
        {
            let mut c = child.lock().unwrap_or_else(|e| e.into_inner());
            if let Ok(Some(status)) = c.try_wait() {
                return status.code();
            }
        }
        if Instant::now() >= deadline {
            kill_tree(child);
            let mut c = child.lock().unwrap_or_else(|e| e.into_inner());
            return c.wait().ok().and_then(|s| s.code());
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn monitor_cancel(shared: &Arc<Shared>) {
    while !shared.stop_monitor.load(Ordering::SeqCst) {
        if shared.opts.cancel.is_cancelled() {
            let mut inner = shared.lock();
            inner.shutting_down = true;
            if let Some(s) = &inner.server {
                kill_tree(&s.child);
            } else {
                // Between a crash and its restart: nothing to kill, just stop.
                drop(inner);
                return;
            }
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(windows)]
fn prepare_for_tree_kill(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
}

#[cfg(unix)]
fn prepare_for_tree_kill(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0);
}

#[cfg(windows)]
fn kill_tree(child: &Arc<Mutex<Child>>) {
    use std::os::windows::process::CommandExt;
    let mut c = child.lock().unwrap_or_else(|e| e.into_inner());
    let _ = Command::new("taskkill")
        .args(["/PID", &c.id().to_string(), "/T", "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .status();
    let _ = c.kill();
}

#[cfg(unix)]
fn kill_tree(child: &Arc<Mutex<Child>>) {
    let mut c = child.lock().unwrap_or_else(|e| e.into_inner());
    let _ = Command::new("kill")
        .args(["-KILL", &format!("-{}", c.id())])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = c.kill();
}
