//! Bridge tests against a scripted server (`indie-fake-lsp`). Path translation uses WSL's
//! real rules (`F:\x` to `/mnt/f/x`) even though the fake server runs on the host.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use indie_exec::{Backend, BackendKind, CancelToken, ExecError, NativeBackend, WslBackend};
use indie_lsp::{BridgeOptions, BridgeState, LspBridge, ServerSpec};
use serde_json::{Value, json};

const FAKE: &str = env!("CARGO_BIN_EXE_indie-fake-lsp");
const WAIT: Duration = Duration::from_secs(20);

/// Translates paths like WSL does, but runs programs on the host.
#[derive(Debug)]
struct PretendWsl(WslBackend);

impl Backend for PretendWsl {
    fn kind(&self) -> BackendKind {
        BackendKind::Wsl
    }
    fn label(&self) -> String {
        "pretend-wsl".into()
    }
    fn is_available(&self) -> bool {
        true
    }
    fn which(&self, tool: &str) -> Option<String> {
        Some(tool.into())
    }
    fn to_backend_path(&self, host: &Path) -> Result<String, ExecError> {
        self.0.to_backend_path(host)
    }
    fn to_host_path(&self, p: &str) -> Option<PathBuf> {
        self.0.to_host_path(p)
    }
    fn command(&self, program: &str, args: &[String], _cwd: &str) -> Command {
        let mut c = Command::new(program);
        c.args(args);
        c
    }
}

fn wsl_spec(extra: &[&str]) -> ServerSpec {
    ServerSpec {
        backend: Arc::new(PretendWsl(WslBackend::with_distro("Ubuntu"))),
        program: FAKE.into(),
        args: extra.iter().map(|s| s.to_string()).collect(),
        cwd: "/mnt/f/Projects/My Chip".into(),
    }
}

fn native_spec(extra: &[&str]) -> ServerSpec {
    ServerSpec {
        backend: Arc::new(NativeBackend::with_search_dirs(vec![])),
        program: FAKE.into(),
        args: extra.iter().map(|s| s.to_string()).collect(),
        cwd: std::env::temp_dir().to_string_lossy().into_owned(),
    }
}

fn fast() -> BridgeOptions {
    BridgeOptions {
        restart_backoff: Duration::from_millis(20),
        shutdown_grace: Duration::from_millis(500),
        write_config: false,
        ..BridgeOptions::default()
    }
}

/// Reads until `pred` accepts a message; panics after [`WAIT`].
fn expect(b: &LspBridge, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
    let end = Instant::now() + WAIT;
    while Instant::now() < end {
        match b.recv_timeout(Duration::from_millis(200)) {
            Ok(m) if pred(&m) => return m,
            Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(e) => panic!(
                "bridge closed while waiting for {what}: {e} ({:?})",
                b.state()
            ),
        }
    }
    panic!("timed out waiting for {what}; state {:?}", b.state());
}

fn is_method(m: &Value, method: &str) -> bool {
    m.get("method").and_then(Value::as_str) == Some(method)
}

fn is_response(m: &Value, id: i64) -> bool {
    m.get("method").is_none() && m["id"] == json!(id)
}

const ROOT_URI: &str = "file:///f%3A/Projects/My%20Chip";
const A_URI: &str = "file:///f%3A/Projects/My%20Chip/rtl/a.sv";

fn initialize(b: &LspBridge) -> Value {
    b.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "processId": 4242, "rootPath": r"F:\Projects\My Chip", "rootUri": ROOT_URI,
        "workspaceFolders": [{"uri": ROOT_URI, "name": "My Chip"}], "capabilities": {}}}),
    )
    .unwrap();
    let r = expect(b, "initialize response", |m| is_response(m, 1));
    b.send(json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}))
        .unwrap();
    r
}

fn open(b: &LspBridge, uri: &str, text: &str) {
    b.send(
        json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {
        "textDocument": {"uri": uri, "languageId": "systemverilog", "version": 1, "text": text}}}),
    )
    .unwrap();
}

#[test]
fn wsl_style_translation_in_both_directions() {
    let b = LspBridge::spawn(wsl_spec(&[]), fast()).unwrap();
    let init = initialize(&b);

    // What the server saw: Linux paths, no editor PID.
    let seen = &init["result"]["received"];
    assert_eq!(seen["processId"], Value::Null);
    assert_eq!(seen["rootUri"], "seen file:///mnt/f/Projects/My%20Chip");
    assert_eq!(seen["rootPath"], "/mnt/f/Projects/My Chip");
    assert_eq!(
        seen["workspaceFolder"],
        "seen file:///mnt/f/Projects/My%20Chip"
    );

    // The server's own request carries a raw-space URI; the client gets host spelling.
    let reg = expect(&b, "registerCapability", |m| {
        is_method(m, "client/registerCapability")
    });
    assert_eq!(
        reg["params"]["registrations"][0]["registerOptions"]["watchers"][0]["globPattern"]["baseUri"],
        ROOT_URI,
        "{reg}"
    );
    // The client answers it; the id round-trips untouched.
    b.send(json!({"jsonrpc": "2.0", "id": 0, "result": null}))
        .unwrap();
    expect(&b, "gotResponse", |m| is_method(m, "fake/gotResponse"));

    // Diagnostics come back under the very URI the client opened.
    open(&b, A_URI, "module a; endmodule\n");
    let diag = expect(&b, "diagnostics", |m| {
        is_method(m, "textDocument/publishDiagnostics")
    });
    assert_eq!(diag["params"]["uri"], A_URI);
    let msg = diag["params"]["diagnostics"][0]["message"]
        .as_str()
        .unwrap();
    assert!(
        msg.starts_with("open file:///mnt/f/Projects/My%20Chip/rtl/a.sv v1 text="),
        "the server must see the WSL path: {msg}"
    );
    assert!(msg.contains("module a; endmodule"), "text untouched: {msg}");

    // Go-to-definition: Location and LocationLink, one in an unopened file.
    b.send(
        json!({"jsonrpc": "2.0", "id": 5, "method": "textDocument/definition",
        "params": {"textDocument": {"uri": A_URI}, "position": {"line": 0, "character": 0}}}),
    )
    .unwrap();
    let def = expect(&b, "definition", |m| is_response(m, 5));
    assert_eq!(def["result"][0]["uri"], A_URI);
    assert_eq!(
        def["result"][1]["targetUri"],
        "file:///f%3A/Projects/My%20Chip/rtl/b.sv"
    );

    // A WorkspaceEdit: map keys are URIs, newText is text.
    b.send(json!({"jsonrpc": "2.0", "id": 6, "method": "fake/edit", "params": {"uri": A_URI}}))
        .unwrap();
    let edit = expect(&b, "edit", |m| is_response(m, 6));
    let changes = edit["result"]["changes"].as_object().unwrap();
    assert!(changes.contains_key(A_URI), "{changes:?}");
    assert_eq!(
        changes[A_URI][0]["newText"],
        "file:///mnt/f/not-a-uri-but-text"
    );
}

#[test]
fn native_backend_leaves_paths_alone_and_keeps_the_pid() {
    let b = LspBridge::spawn(native_spec(&[]), fast()).unwrap();
    let init = initialize(&b);
    assert_eq!(init["result"]["received"]["processId"], 4242);
    assert_eq!(
        init["result"]["received"]["rootUri"],
        format!("seen {ROOT_URI}")
    );
    open(&b, A_URI, "x");
    let diag = expect(&b, "diagnostics", |m| {
        is_method(m, "textDocument/publishDiagnostics")
    });
    assert_eq!(diag["params"]["uri"], A_URI);
    assert!(
        diag["params"]["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .starts_with(&format!("open {A_URI} v1")),
    );
}

#[test]
fn clean_shutdown_sequence_is_not_restarted() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("exit-marker");
    let b = LspBridge::spawn(
        native_spec(&["--exit-marker", marker.to_str().unwrap()]),
        fast(),
    )
    .unwrap();
    initialize(&b);
    b.send(json!({"jsonrpc": "2.0", "id": 9, "method": "shutdown"}))
        .unwrap();
    expect(&b, "shutdown response", |m| is_response(m, 9));
    b.send(json!({"jsonrpc": "2.0", "method": "exit"})).unwrap();
    assert!(b.recv().is_none(), "channel closes after exit");
    assert_eq!(b.state(), BridgeState::Stopped);
    assert_eq!(b.restarts(), 0);
    assert!(marker.exists(), "server saw shutdown then exit");
    assert!(b.send(json!({"method": "x"})).is_err());
}

#[test]
fn dropping_the_bridge_shuts_the_server_down_gracefully() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("exit-marker");
    {
        let b = LspBridge::spawn(
            native_spec(&["--exit-marker", marker.to_str().unwrap()]),
            fast(),
        )
        .unwrap();
        initialize(&b);
    }
    assert!(marker.exists(), "drop must send shutdown then exit");
}

#[test]
fn a_server_that_ignores_exit_is_killed_after_the_grace_period() {
    let dir = tempfile::tempdir().unwrap();
    let beat = dir.path().join("heartbeat");
    let started = Instant::now();
    {
        let b = LspBridge::spawn(
            native_spec(&["--ignore-exit", "--heartbeat", beat.to_str().unwrap()]),
            fast(),
        )
        .unwrap();
        initialize(&b);
    }
    assert!(started.elapsed() < Duration::from_secs(15));
    std::thread::sleep(Duration::from_millis(300));
    let len = std::fs::metadata(&beat).map(|m| m.len()).unwrap_or(0);
    assert!(len > 0, "the server did keep running after exit");
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(
        std::fs::metadata(&beat).unwrap().len(),
        len,
        "heartbeat stopped, so the process was killed"
    );
}

#[test]
fn cancel_kills_the_server_and_closes_the_bridge() {
    let cancel = CancelToken::new();
    let b = LspBridge::spawn(
        native_spec(&[]),
        BridgeOptions {
            cancel: cancel.clone(),
            ..fast()
        },
    )
    .unwrap();
    initialize(&b);
    let t = Instant::now();
    cancel.cancel();
    while b.recv().is_some() {}
    assert_eq!(b.state(), BridgeState::Stopped);
    assert_eq!(b.restarts(), 0);
    assert!(t.elapsed() < Duration::from_secs(10));
}

#[test]
fn crash_restarts_the_server_and_replays_open_documents() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("crash-marker");
    let b = LspBridge::spawn(
        wsl_spec(&["--crash-marker", marker.to_str().unwrap()]),
        fast(),
    )
    .unwrap();
    initialize(&b);
    open(&b, A_URI, "old text");
    expect(&b, "first diagnostics", |m| {
        is_method(m, "textDocument/publishDiagnostics")
    });
    // An incremental edit the replay must include (the fake only reports full sync, so
    // send a full replacement).
    b.send(
        json!({"jsonrpc": "2.0", "method": "textDocument/didChange", "params": {
        "textDocument": {"uri": A_URI, "version": 2},
        "contentChanges": [{"text": "new text"}]}}),
    )
    .unwrap();
    expect(&b, "change diagnostics", |m| {
        m["params"]["diagnostics"][0]["message"]
            .as_str()
            .is_some_and(|s| s.starts_with("change v2"))
    });

    // A request that will never be answered, then the crash.
    b.send(json!({"jsonrpc": "2.0", "id": 77, "method": "fake/hang", "params": {}}))
        .unwrap();
    b.send(json!({"jsonrpc": "2.0", "method": "fake/crash", "params": {}}))
        .unwrap();

    let failed = expect(&b, "error for the in-flight request", |m| {
        is_response(m, 77)
    });
    assert!(
        failed["error"]["message"]
            .as_str()
            .unwrap()
            .contains("crashed"),
        "{failed}"
    );

    expect(&b, "restart notice", |m| is_method(m, "window/showMessage"));
    // The new server was initialized again and the document reopened with current text
    // and the host URI.
    let reopened = expect(&b, "replayed didOpen", |m| {
        is_method(m, "textDocument/publishDiagnostics")
            && m["params"]["diagnostics"][0]["message"]
                .as_str()
                .is_some_and(|s| s.starts_with("open "))
    });
    assert_eq!(reopened["params"]["uri"], A_URI);
    let msg = reopened["params"]["diagnostics"][0]["message"]
        .as_str()
        .unwrap();
    assert!(msg.contains("v2") && msg.contains("new text"), "{msg}");
    assert!(
        msg.contains("file:///mnt/f/Projects/My%20Chip/rtl/a.sv"),
        "{msg}"
    );

    // Normal service resumes, and the client's request ids keep working.
    b.send(json!({"jsonrpc": "2.0", "id": 78, "method": "fake/ping"}))
        .unwrap();
    assert_eq!(expect(&b, "pong", |m| is_response(m, 78))["result"], "pong");
    assert_eq!(b.restarts(), 1);
    assert_eq!(b.state(), BridgeState::Running);
    assert!(b.stderr_tail().iter().any(|l| l.contains("crashing now")));
}

#[test]
fn a_server_that_keeps_crashing_exhausts_the_restart_budget() {
    let b = LspBridge::spawn(
        native_spec(&["--exit-on-start"]),
        BridgeOptions {
            max_restarts: 2,
            ..fast()
        },
    )
    .unwrap();
    let giving_up = expect(&b, "give-up notice", |m| is_method(m, "window/showMessage"));
    assert_eq!(giving_up["params"]["type"], 1);
    assert!(
        giving_up["params"]["message"]
            .as_str()
            .unwrap()
            .contains("keeps crashing"),
        "{giving_up}"
    );
    assert!(b.recv().is_none());
    assert!(matches!(b.state(), BridgeState::Failed(_)));
    assert_eq!(b.restarts(), 2);
    assert!(matches!(
        b.send(json!({"method": "x"})),
        Err(indie_lsp::LspError::Closed)
    ));
}

#[test]
fn a_missing_server_program_is_a_spawn_error() {
    let mut spec = native_spec(&[]);
    spec.program = "definitely-not-a-real-lsp-server".into();
    match LspBridge::spawn(spec, fast()) {
        Err(indie_lsp::LspError::Spawn { program, .. }) => {
            assert_eq!(program, "definitely-not-a-real-lsp-server")
        }
        Err(e) => panic!("wrong error: {e}"),
        Ok(_) => panic!("must not start"),
    }
}

#[test]
fn serve_runs_the_protocol_over_byte_streams() {
    use indie_lsp::framing::{encode, read_message};

    let b = Arc::new(LspBridge::spawn(wsl_spec(&[]), fast()).unwrap());
    let mut input = Vec::new();
    for m in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "processId": null, "rootUri": ROOT_URI, "capabilities": {}}}),
        json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "fake/ping"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "shutdown"}),
        json!({"jsonrpc": "2.0", "method": "exit"}),
    ] {
        input.extend(encode(&m));
    }
    let mut output = Vec::new();
    indie_lsp::serve(b.clone(), std::io::Cursor::new(input), &mut output).unwrap();
    b.shutdown();
    let mut r = std::io::Cursor::new(output);
    let mut ids = Vec::new();
    while let Some(m) = read_message(&mut r).unwrap() {
        if m.get("method").is_none() {
            ids.push(m["id"].as_i64().unwrap());
        }
    }
    assert_eq!(ids, vec![1, 2, 3]);
}
