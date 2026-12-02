//! The editor's language server (task 2E): one `slang-server` per open project, run through
//! `indie_lsp::LspBridge`, and the Verible formatter for "Format document".
//!
//! **Transport: Tauri IPC, not a socket.** The webview sends each LSP message with the
//! `lsp_send` command and receives the server's messages as `indie:lsp-message` events, so no
//! port is opened and there is no token to leak. The bridge already works in host paths and
//! URIs, so the webview sees exactly what an editor on the host would.
//!
//! Lifecycle: `lsp_start(root)` replaces any running session (a reloaded page must not leave
//! one behind), `lsp_stop` ends it, and closing the window stops it too (see `lib.rs`).
//! Stopping shuts the server down and kills its whole process tree (the bridge does that on
//! drop). Crash restarts are the bridge's; this module only reports the state it sees as
//! `indie:lsp-status` events.
//!
//! This is the human's editor. The agent has no way to reach these commands.
//!
//! Everything except the Tauri glue is plain Rust and is tested below without a window.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use indie_core::Workspace;
use indie_lsp::fmt::{FileStatus, FmtOptions, format_files};
use indie_lsp::{BridgeOptions, BridgeState, LspBridge, SERVER_TOOL};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, State};

use crate::files::resolve_user_path;

/// Tauri event carrying one server message (`LspEvent::Message`).
pub const LSP_MESSAGE: &str = "indie:lsp-message";
/// Tauri event carrying a state change (`LspEvent::Status`).
pub const LSP_STATUS: &str = "indie:lsp-status";

const POLL: Duration = Duration::from_millis(150);
const LOG_LINES: usize = 12;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the pump thread reports. Every event names its session, so the webview can ignore
/// the stragglers of one it has already replaced.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum LspEvent {
    Message {
        session: u64,
        message: Value,
    },
    Status {
        session: u64,
        /// `running`, `restarting`, `stopped` or `failed`.
        state: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        restarts: u32,
        /// The last lines the server wrote to stderr (only when it failed).
        log: Vec<String>,
    },
}

impl LspEvent {
    fn name(&self) -> &'static str {
        match self {
            Self::Message { .. } => LSP_MESSAGE,
            Self::Status { .. } => LSP_STATUS,
        }
    }
}

pub type Emit = Arc<dyn Fn(LspEvent) + Send + Sync>;

/// Returned by `lsp_start`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct StartInfo {
    pub session: u64,
    /// The backend running the server (`native`, `wsl:Ubuntu`, ...).
    pub backend: String,
}

/// One diagnostic from the formatter (a syntax error Verible stopped at).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FormatProblem {
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub message: String,
}

/// Result of formatting a buffer. `text` is `None` when nothing changes or on a syntax error.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FormatOutcome {
    pub text: Option<String>,
    pub problems: Vec<FormatProblem>,
}

struct Session {
    id: u64,
    bridge: Arc<LspBridge>,
    /// Set before stopping so the pump thread stays quiet.
    quiet: Arc<AtomicBool>,
}

#[derive(Default)]
struct Inner {
    session: Mutex<Option<Session>>,
    /// The workspace of the last `lsp_start`, kept even when the server could not start, so
    /// formatting works without slang-server.
    workspace: Mutex<Option<Arc<Workspace>>>,
    ids: AtomicU64,
    fmt_files: AtomicU64,
}

/// Tauri-managed state. Cloning shares it (the blocking pool needs an owned handle).
#[derive(Clone, Default)]
pub struct LspHost {
    inner: Arc<Inner>,
}

impl LspHost {
    /// Starts slang-server for `ws`, replacing a running session.
    pub fn start(&self, ws: Arc<Workspace>, emit: Emit) -> Result<StartInfo, String> {
        self.stop();
        *lock(&self.inner.workspace) = Some(ws.clone());
        let backend = ws
            .toolchain
            .resolve(SERVER_TOOL)
            .map_err(|e| e.to_string())?
            .backend
            .label();
        let bridge =
            LspBridge::start_with(&ws, BridgeOptions::default()).map_err(|e| format!("{e}"))?;
        Ok(self.attach(bridge, backend, emit))
    }

    /// Takes over an already running bridge (tests start one with a scripted server).
    pub fn attach(&self, bridge: LspBridge, backend: String, emit: Emit) -> StartInfo {
        self.stop();
        let id = self.inner.ids.fetch_add(1, Ordering::SeqCst) + 1;
        let bridge = Arc::new(bridge);
        let quiet = Arc::new(AtomicBool::new(false));
        {
            let (bridge, quiet) = (bridge.clone(), quiet.clone());
            thread::spawn(move || pump(&bridge, id, &emit, &quiet));
        }
        *lock(&self.inner.session) = Some(Session { id, bridge, quiet });
        StartInfo {
            session: id,
            backend,
        }
    }

    /// Forwards a client message (host paths) to the server of `session`.
    pub fn send(&self, session: u64, message: Value) -> Result<(), String> {
        let bridge = {
            let guard = lock(&self.inner.session);
            match guard.as_ref() {
                Some(s) if s.id == session => s.bridge.clone(),
                _ => return Err("the language server session has ended".into()),
            }
        };
        bridge.send(message).map_err(|e| e.to_string())
    }

    /// Shuts the server down (and kills its process tree after the grace period).
    pub fn stop(&self) {
        let taken = lock(&self.inner.session).take();
        if let Some(s) = taken {
            s.quiet.store(true, Ordering::SeqCst);
            s.bridge.shutdown();
        }
    }

    pub fn current(&self) -> Option<u64> {
        lock(&self.inner.session).as_ref().map(|s| s.id)
    }

    /// Formats `text` as if it were the file `path` (inside the project) and returns the new
    /// text when it differs.
    pub fn format(&self, path: &str, text: &str) -> Result<FormatOutcome, String> {
        let ws = lock(&self.inner.workspace)
            .clone()
            .ok_or_else(|| "no project is open".to_string())?;
        let n = self.inner.fmt_files.fetch_add(1, Ordering::SeqCst);
        format_buffer(&ws, path, text, n)
    }
}

/// Reads the bridge until it closes, forwarding messages and state changes.
fn pump(bridge: &LspBridge, session: u64, emit: &Emit, quiet: &AtomicBool) {
    let status = |bridge: &LspBridge| status_event(session, bridge);
    let mut last = bridge.state();
    emit(status(bridge));
    loop {
        match bridge.recv_timeout(POLL) {
            Ok(message) => {
                if quiet.load(Ordering::SeqCst) {
                    break;
                }
                emit(LspEvent::Message { session, message });
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if quiet.load(Ordering::SeqCst) {
            return;
        }
        let now = bridge.state();
        if now != last {
            emit(status(bridge));
            last = now;
        }
    }
    if !quiet.load(Ordering::SeqCst) {
        emit(status(bridge));
    }
}

fn status_event(session: u64, bridge: &LspBridge) -> LspEvent {
    let (state, detail, log) = match bridge.state() {
        BridgeState::Running => ("running", None, Vec::new()),
        BridgeState::Restarting => ("restarting", None, Vec::new()),
        BridgeState::Stopped => ("stopped", None, Vec::new()),
        BridgeState::Failed(why) => {
            let tail = bridge.stderr_tail();
            let from = tail.len().saturating_sub(LOG_LINES);
            ("failed", Some(why), tail[from..].to_vec())
        }
    };
    LspEvent::Status {
        session,
        state: state.to_string(),
        detail,
        restarts: bridge.restarts(),
        log,
    }
}

/// Deletes the scratch file when done, whatever happens.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Formats a buffer through Verible. The text goes to a scratch file next to the server's own
/// (`.slang/local/`, inside the project so every backend can see it), because `indie fmt`
/// works on files.
pub fn format_buffer(
    ws: &Workspace,
    path: &str,
    text: &str,
    counter: u64,
) -> Result<FormatOutcome, String> {
    let root = ws.project.root();
    let real = resolve_user_path(root, path).map_err(|e| format!("{e:#}"))?;
    let ext = real
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| matches!(*e, "v" | "sv" | "vh" | "svh"))
        .ok_or_else(|| format!("{path} is not a Verilog or SystemVerilog file"))?;
    let dir = root.join(".slang").join("local");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let scratch = Scratch(dir.join(format!("fmt-{}-{counter}.{ext}", std::process::id())));
    std::fs::write(&scratch.0, text).map_err(|e| format!("cannot write the scratch file: {e}"))?;

    let report = format_files(ws, std::slice::from_ref(&scratch.0), &FmtOptions::default())
        .map_err(|e| format!("{e:#}"))?;
    let problems = report
        .diagnostics
        .iter()
        .map(|d| FormatProblem {
            line: d.line,
            column: d.column,
            message: d.message.clone(),
        })
        .collect();
    let status = report.files.first().map(|f| f.status);
    let text = match status {
        Some(FileStatus::Formatted) => Some(
            std::fs::read_to_string(&scratch.0)
                .map_err(|e| format!("cannot read the formatted text: {e}"))?,
        ),
        _ => None,
    };
    Ok(FormatOutcome { text, problems })
}

/// The workspace for `root` (nearest `indie.toml` upwards).
fn open_workspace(root: &Path) -> Result<Arc<Workspace>, String> {
    Workspace::open(root)
        .map(Arc::new)
        .map_err(|e| format!("{e:#}"))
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

/// Starts the language server for the project containing `root`, replacing a running one.
#[tauri::command]
pub async fn lsp_start(
    app: AppHandle,
    state: State<'_, LspHost>,
    root: String,
) -> Result<StartInfo, String> {
    let host = state.inner().clone();
    let emit: Emit = Arc::new(move |event: LspEvent| {
        let _ = app.emit(event.name(), &event);
    });
    blocking(move || {
        let ws = open_workspace(Path::new(&root))?;
        host.start(ws, emit)
    })
    .await
}

/// Sends one JSON-RPC message (host paths and URIs) to the server of `session`.
#[tauri::command]
pub fn lsp_send(state: State<'_, LspHost>, session: u64, message: Value) -> Result<(), String> {
    state.send(session, message)
}

#[tauri::command]
pub async fn lsp_stop(state: State<'_, LspHost>) -> Result<(), String> {
    let host = state.inner().clone();
    blocking(move || {
        host.stop();
        Ok(())
    })
    .await
}

/// Formats an editor buffer with Verible. Does not touch the file on disk.
#[tauri::command]
pub async fn lsp_format(
    state: State<'_, LspHost>,
    path: String,
    text: String,
) -> Result<FormatOutcome, String> {
    let host = state.inner().clone();
    blocking(move || host.format(&path, &text)).await
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use indie_core::Project;
    use indie_core::Toolchain;
    use indie_exec::NativeBackend;

    use super::*;

    fn empty_toolchain() -> Toolchain {
        Toolchain::new(
            Arc::new(NativeBackend::with_search_dirs(vec![])),
            None,
            Default::default(),
        )
    }

    fn project(dir: &Path) -> Arc<Workspace> {
        indie_project::templates::create(dir, "demo", "counter").unwrap();
        Arc::new(Workspace::with_toolchain(
            Project::load(dir).unwrap(),
            empty_toolchain(),
        ))
    }

    #[test]
    fn events_serialise_the_way_the_webview_parses_them() {
        let msg = LspEvent::Message {
            session: 3,
            message: serde_json::json!({"jsonrpc": "2.0", "method": "initialized"}),
        };
        assert_eq!(
            serde_json::to_value(&msg).unwrap(),
            serde_json::json!({"session": 3, "message": {"jsonrpc": "2.0", "method": "initialized"}})
        );
        let st = LspEvent::Status {
            session: 3,
            state: "failed".into(),
            detail: Some("crashed".into()),
            restarts: 3,
            log: vec!["boom".into()],
        };
        assert_eq!(
            serde_json::to_value(&st).unwrap(),
            serde_json::json!({"session": 3, "state": "failed", "detail": "crashed", "restarts": 3, "log": ["boom"]})
        );
        let ok = LspEvent::Status {
            session: 4,
            state: "running".into(),
            detail: None,
            restarts: 0,
            log: vec![],
        };
        assert!(serde_json::to_value(&ok).unwrap().get("detail").is_none());
        assert_eq!(msg.name(), LSP_MESSAGE);
        assert_eq!(ok.name(), LSP_STATUS);
    }

    #[test]
    fn a_missing_slang_server_is_a_clear_error_and_formatting_still_has_a_project() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project(&tmp.path().join("p"));
        let host = LspHost::default();
        let events = Arc::new(AtomicUsize::new(0));
        let counter = events.clone();
        let emit: Emit = Arc::new(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        let err = host.start(ws, emit).unwrap_err();
        assert!(err.contains("slang-server"), "{err}");
        assert_eq!(host.current(), None);
        assert_eq!(events.load(Ordering::SeqCst), 0);
        // The workspace is kept, so formatting reaches the "Verible is missing" error
        // rather than "no project is open".
        let err = host
            .format("rtl/counter.v", "module m; endmodule\n")
            .unwrap_err();
        assert!(!err.contains("no project"), "{err}");
        // And sending to a session that does not exist fails cleanly.
        assert!(host.send(1, serde_json::json!({})).is_err());
    }

    #[test]
    fn formatting_refuses_paths_outside_the_project_and_other_file_types() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project(&tmp.path().join("p"));
        std::fs::write(tmp.path().join("outside.sv"), "module x; endmodule\n").unwrap();
        let outside = tmp.path().join("outside.sv");
        let e = format_buffer(&ws, outside.to_str().unwrap(), "x", 0).unwrap_err();
        assert!(e.contains("outside the project"), "{e}");
        let e = format_buffer(&ws, "../outside.sv", "x", 0).unwrap_err();
        assert!(e.contains("outside") || e.contains("not allowed"), "{e}");
        let e = format_buffer(&ws, "indie.toml", "x", 0).unwrap_err();
        assert!(e.contains("not a Verilog"), "{e}");
        // Nothing is left behind in the project.
        assert!(!ws.project.root().join(".slang").exists());
    }

    // ---- real slang-server and Verible (ignored) ------------------------------------------

    /// A generated SystemVerilog design of about 5,000 lines: 220 small blocks, a package and
    /// a top that instantiates them.
    fn generated_project(dir: &Path) -> (usize, String) {
        std::fs::create_dir_all(dir.join("rtl")).unwrap();
        std::fs::write(
            dir.join("indie.toml"),
            "[project]\nname = \"big\"\ntop = \"top\"\n\n[sources]\nrtl = [\"rtl/**/*.sv\"]\n",
        )
        .unwrap();
        let mut text = String::from("package big_pkg;\n  localparam int W = 8;\nendpackage\n\n");
        let blocks = 220;
        for i in 0..blocks {
            text.push_str(&format!(
                "module blk_{i} import big_pkg::*; (\n    input  logic         clk,\n    input  logic         rst,\n    input  logic [W-1:0] din,\n    output logic [W-1:0] dout\n);\n    logic [W-1:0] r0, r1;\n    always_ff @(posedge clk) begin\n        if (rst) begin\n            r0 <= '0;\n            r1 <= '0;\n        end else begin\n            r0 <= din + W'({i} % 251);\n            r1 <= r0 ^ din;\n        end\n    end\n    assign dout = r1;\n    // filler comment {i}\n    // filler comment {i}\nendmodule\n\n"
            ));
        }
        text.push_str("module top import big_pkg::*; (input logic clk, input logic rst, input logic [W-1:0] din, output logic [W-1:0] dout);\n");
        for i in 0..blocks {
            let din = if i == 0 {
                "din".to_string()
            } else {
                format!("d{}", i - 1)
            };
            text.push_str(&format!(
                "    logic [W-1:0] d{i};\n    blk_{i} u{i} (.clk(clk), .rst(rst), .din({din}), .dout(d{i}));\n"
            ));
        }
        text.push_str(&format!("    assign dout = d{};\nendmodule\n", blocks - 1));
        std::fs::write(dir.join("rtl/big.sv"), &text).unwrap();
        (text.lines().count(), text)
    }

    struct Probe {
        rx: std::sync::mpsc::Receiver<LspEvent>,
    }

    impl Probe {
        fn wait(
            &self,
            what: &str,
            secs: u64,
            pred: impl Fn(&Value) -> bool,
        ) -> (Value, std::time::Instant) {
            let end = std::time::Instant::now() + Duration::from_secs(secs);
            while std::time::Instant::now() < end {
                if let Ok(LspEvent::Message { message, .. }) =
                    self.rx.recv_timeout(Duration::from_millis(50))
                    && pred(&message)
                {
                    return (message, std::time::Instant::now());
                }
            }
            panic!("timed out waiting for {what}");
        }
    }

    fn percentile(sorted: &[f64], p: f64) -> f64 {
        sorted[((sorted.len() as f64 - 1.0) * p).round() as usize]
    }

    /// Measures round trips to a real slang-server on a generated 5,000-line file, through the
    /// same host, pump thread and event path the app uses (everything except the webview).
    /// Run: `INDIE_TOOL_PATH=<dir with slang-server> cargo test -p indie-app lsp:: -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs slang-server (PATH or INDIE_TOOL_PATH); prints the latency numbers"]
    fn real_slang_latency_on_a_5000_line_file() {
        use serde_json::json;
        use std::time::Instant;

        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap().join("big chip");
        let (lines, text) = generated_project(&root);
        assert!(lines >= 4900, "{lines} lines");
        let ws = Arc::new(Workspace::open(&root).unwrap());
        let host = LspHost::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let emit: Emit = Arc::new(move |e| {
            let _ = lock(&tx).send(e);
        });
        let info = host.start(ws, emit).unwrap();
        let probe = Probe { rx };
        let uri_root = indie_lsp::uri::path_to_uri(
            &root.to_string_lossy(),
            indie_lsp::uri::DriveStyle {
                lowercase_drive: true,
                encode_colon: true,
            },
        );
        let uri = format!("{uri_root}/rtl/big.sv");
        let session = info.session;

        let t0 = Instant::now();
        host.send(
            session,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "processId": null, "rootUri": uri_root,
            "workspaceFolders":[{"uri": uri_root, "name":"big"}],
            "capabilities":{"textDocument":{"publishDiagnostics":{}}}}}),
        )
        .unwrap();
        probe.wait("initialize", 60, |m| {
            m.get("method").is_none() && m["id"] == json!(1)
        });
        host.send(
            session,
            json!({"jsonrpc":"2.0","method":"initialized","params":{}}),
        )
        .unwrap();
        host.send(
            session,
            json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{
            "uri": uri, "languageId":"systemverilog","version":1,"text": text}}}),
        )
        .unwrap();
        let is_diag = |m: &Value| {
            m["method"] == "textDocument/publishDiagnostics" && m["params"]["uri"] == json!(uri)
        };
        probe.wait("first diagnostics", 120, is_diag);
        let first = t0.elapsed();

        // Typing: insert one character in a comment in the middle of the file, then wait for
        // the diagnostics the server publishes for the new version.
        let mid = lines / 2;
        let mut version = 1;
        let mut typing = Vec::new();
        for i in 0..15 {
            version += 1;
            let sent = Instant::now();
            host.send(
                session,
                json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{
                "textDocument":{"uri": uri,"version":version},
                "contentChanges":[{"range":{"start":{"line":mid,"character":0},"end":{"line":mid,"character":0}},"text":"x"}]}}),
            )
            .unwrap();
            let (_, at) = probe.wait("diagnostics after an edit", 30, is_diag);
            // Remove it again so the file stays valid.
            version += 1;
            host.send(
                session,
                json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{
                "textDocument":{"uri": uri,"version":version},
                "contentChanges":[{"range":{"start":{"line":mid,"character":0},"end":{"line":mid,"character":1}},"text":""}]}}),
            )
            .unwrap();
            probe.wait("diagnostics after the undo", 30, is_diag);
            if i >= 2 {
                typing.push((at - sent).as_secs_f64() * 1000.0);
            }
        }

        // Requests on the big file.
        // Returns the sorted-later samples and how many requests the server answered with an
        // error (a slang-server bug on one position must not hide the other numbers).
        let ask = |method: &str, line: usize, character: usize, n: i64| -> (Vec<f64>, u32) {
            let mut out = Vec::new();
            let mut errors = 0;
            for k in 0..20 {
                let id = n * 100 + k;
                let sent = Instant::now();
                host.send(
                    session,
                    json!({"jsonrpc":"2.0","id":id,"method":method,"params":{
                    "textDocument":{"uri": uri},"position":{"line":line,"character":character},
                    "context":{"triggerKind":1}}}),
                )
                .unwrap();
                let (m, at) = probe.wait(method, 30, |m| {
                    m.get("method").is_none() && m["id"] == json!(id)
                });
                if m.get("error").is_some() {
                    errors += 1;
                    if errors == 1 {
                        println!(
                            "LATENCY note: {method} at {line}:{character} answered {}",
                            m["error"]
                        );
                    }
                }
                if k == 0 {
                    let shown = m["result"].to_string();
                    println!(
                        "LATENCY first {method} result: {}",
                        &shown[..shown.len().min(160)]
                    );
                }
                if k >= 2 {
                    out.push((at - sent).as_secs_f64() * 1000.0);
                }
            }
            (out, errors)
        };
        let inst_line = text.lines().position(|l| l.contains("blk_80 u80")).unwrap();
        let blk_line = text
            .lines()
            .position(|l| l.contains("r0 <= din + W'(80 % 251)"))
            .unwrap();
        let (hover, _) = ask("textDocument/hover", inst_line, 5, 2);
        let (def, _) = ask("textDocument/definition", inst_line, 5, 3);
        let (comp, comp_errors) = ask("textDocument/completion", blk_line, 20, 4);
        let (comp2, comp2_errors) = ask("textDocument/completion", inst_line, 12, 5);

        let report = |name: &str, mut v: Vec<f64>| {
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            println!(
                "LATENCY {name:<28} n={:<3} p50={:>7.1} ms  p95={:>7.1} ms  max={:>7.1} ms",
                v.len(),
                percentile(&v, 0.5),
                percentile(&v, 0.95),
                v.last().unwrap()
            );
        };
        println!(
            "LATENCY file: {lines} lines, {} bytes, backend {}",
            text.len(),
            info.backend
        );
        println!(
            "LATENCY start to first diagnostics: {:.0} ms (server start + parse)",
            first.as_secs_f64() * 1000.0
        );
        report("edit -> publishDiagnostics", typing);
        report("hover", hover);
        report("definition", def);
        report("completion (in a block)", comp);
        report("completion (instance line)", comp2);
        println!("LATENCY completion errors: {comp_errors} and {comp2_errors} of 20");
        host.stop();
        assert_eq!(host.current(), None);
    }

    #[test]
    #[ignore = "needs verible-verilog-format (PATH or INDIE_TOOL_PATH)"]
    fn real_verible_formats_a_buffer_without_touching_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap().join("fmt chip");
        indie_project::templates::create(&root, "demo", "counter").unwrap();
        let ws = Workspace::open(&root).unwrap();
        let on_disk = std::fs::read_to_string(root.join("rtl/counter.v")).unwrap();

        let messy = "module m(input a,output b);\nassign   b=a;\n   endmodule\n";
        let out = format_buffer(&ws, "rtl/counter.v", messy, 1).unwrap();
        let text = out.text.expect("Verible should change this");
        assert!(text.contains("assign b = a;"), "{text}");
        assert!(out.problems.is_empty());
        // Already formatted text comes back unchanged.
        let again = format_buffer(&ws, "rtl/counter.v", &text, 2).unwrap();
        assert!(again.text.is_none());
        // A syntax error is reported with a position and no text.
        let bad = format_buffer(&ws, "rtl/counter.v", "module m(;\n", 3).unwrap();
        assert!(bad.text.is_none());
        assert_eq!(bad.problems[0].line, Some(1), "{:?}", bad.problems);
        // The file on disk and the project folder are untouched.
        assert_eq!(
            std::fs::read_to_string(root.join("rtl/counter.v")).unwrap(),
            on_disk
        );
        let left: Vec<_> = std::fs::read_dir(root.join(".slang/local"))
            .unwrap()
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }
}
