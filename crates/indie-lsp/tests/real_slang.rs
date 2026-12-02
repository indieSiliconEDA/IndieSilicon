//! Tests against a real slang-server. All `#[ignore]`d; run with
//! `cargo test -p indie-lsp --test real_slang -- --ignored`.
//!
//! - `native_*` needs `slang-server` on PATH or in `INDIE_TOOL_PATH`.
//! - `wsl_*` needs WSL (Windows only) and `INDIE_SLANG_WSL_PATH`: the Linux
//!   `slang-server` binary as WSL sees it, e.g. `/mnt/f/tools/slang-server`.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use indie_core::Workspace;
use indie_exec::{Backend, WslBackend};
use indie_lsp::uri::{DriveStyle, path_to_uri};
use indie_lsp::{BridgeOptions, LspBridge, ServerSpec};
use serde_json::{Value, json};

const TOML: &str = r#"[project]
name = "counter"
top = "counter"

[sources]
rtl = ["rtl/**/*.sv"]
"#;

/// A counter with one seeded error: `undeclared_sig` is not declared.
const COUNTER: &str = "module counter #(parameter WIDTH = 8) (
    input  logic clk, input logic rst, input logic en,
    output logic [WIDTH-1:0] count
);
    always_ff @(posedge clk) begin
        if (rst) count <= '0;
        else if (en) count <= count + undeclared_sig;
    end
endmodule
";

/// A project in a directory whose name has a space, like many Windows user folders.
fn project() -> (tempfile::TempDir, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap().join("my chip");
    fs::create_dir_all(root.join("rtl")).unwrap();
    fs::write(root.join("indie.toml"), TOML).unwrap();
    fs::write(root.join("rtl/counter.sv"), COUNTER).unwrap();
    (tmp, root)
}

/// How VS Code spells file URIs on Windows; plain `file://` + path elsewhere.
fn client_uri(p: &Path) -> String {
    let s = p.to_string_lossy();
    let style = DriveStyle {
        lowercase_drive: true,
        encode_colon: true,
    };
    path_to_uri(&s, style)
}

fn wait_for(b: &LspBridge, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
    let end = Instant::now() + Duration::from_secs(60);
    while Instant::now() < end {
        if let Ok(m) = b.recv_timeout(Duration::from_millis(250))
            && pred(&m)
        {
            return m;
        }
    }
    panic!(
        "timed out waiting for {what}; server stderr:\n{}",
        b.stderr_tail().join("\n")
    );
}

fn exercise(b: &LspBridge, root: &Path) {
    let root_uri = client_uri(root);
    let file = root.join("rtl").join("counter.sv");
    let file_uri = client_uri(&file);

    b.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "processId": std::process::id(), "rootUri": root_uri,
        "workspaceFolders": [{"uri": root_uri, "name": "my chip"}],
        "capabilities": {"textDocument": {"publishDiagnostics": {}}}}}),
    )
    .unwrap();
    let init = wait_for(b, "initialize", |m| {
        m.get("method").is_none() && m["id"] == json!(1)
    });
    assert!(
        init["result"]["capabilities"]["hoverProvider"].as_bool() == Some(true),
        "{init}"
    );
    b.send(json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}))
        .unwrap();
    b.send(
        json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {
        "textDocument": {"uri": file_uri, "languageId": "systemverilog",
                         "version": 1, "text": COUNTER}}}),
    )
    .unwrap();

    // The seeded error arrives under the host URI the editor used.
    let diag = wait_for(b, "diagnostics with the seeded error", |m| {
        m["method"] == "textDocument/publishDiagnostics"
            && m["params"]["diagnostics"]
                .as_array()
                .is_some_and(|d| !d.is_empty())
    });
    assert_eq!(diag["params"]["uri"], json!(file_uri), "{diag}");
    let first = &diag["params"]["diagnostics"][0];
    assert!(
        first["message"]
            .as_str()
            .unwrap()
            .contains("undeclared_sig"),
        "{first}"
    );
    assert_eq!(first["range"]["start"]["line"], 6);

    // Hover on `count` in the port list answers with something.
    b.send(
        json!({"jsonrpc": "2.0", "id": 2, "method": "textDocument/hover", "params": {
        "textDocument": {"uri": file_uri}, "position": {"line": 2, "character": 31}}}),
    )
    .unwrap();
    let hover = wait_for(b, "hover", |m| {
        m.get("method").is_none() && m["id"] == json!(2)
    });
    assert!(hover.get("error").is_none(), "{hover}");
    assert!(!hover["result"].is_null(), "no hover: {hover}");

    b.send(json!({"jsonrpc": "2.0", "id": 3, "method": "shutdown"}))
        .unwrap();
    wait_for(b, "shutdown", |m| {
        m.get("method").is_none() && m["id"] == json!(3)
    });
    b.send(json!({"jsonrpc": "2.0", "method": "exit"})).unwrap();
    while b.recv().is_some() {}
}

#[test]
#[ignore = "needs slang-server (PATH or INDIE_TOOL_PATH)"]
fn native_diagnostics_arrive_with_the_host_uri() {
    let (_tmp, root) = project();
    let ws = Workspace::open(&root).unwrap();
    let bridge = LspBridge::start(&ws).unwrap();
    assert!(bridge.config_outcome().is_some());
    exercise(&bridge, &root);
    // The generated configuration is what made `--top counter` apply.
    let list = fs::read_to_string(root.join(".slang/local/indie.f")).unwrap();
    assert!(list.contains("--top counter") && list.contains("rtl/counter.sv"));
}

#[test]
#[ignore = "needs WSL and INDIE_SLANG_WSL_PATH (Linux slang-server path inside WSL)"]
fn wsl_diagnostics_arrive_with_the_host_uri() {
    let program = std::env::var("INDIE_SLANG_WSL_PATH").expect("INDIE_SLANG_WSL_PATH");
    let (_tmp, root) = project();
    let ws = Workspace::open(&root).unwrap();
    indie_lsp::config::write_config(&ws.project).unwrap();
    let backend: Arc<dyn Backend> = Arc::new(WslBackend::detect());
    assert!(backend.is_available(), "no WSL distro");
    let spec = ServerSpec {
        cwd: backend.to_backend_cwd(&root).unwrap(),
        backend,
        program,
        args: vec![],
    };
    let bridge = LspBridge::spawn(spec, BridgeOptions::default()).unwrap();
    exercise(&bridge, &root);
}
