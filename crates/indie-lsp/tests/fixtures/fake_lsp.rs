//! A scripted LSP server for the bridge tests. It answers just enough protocol to show what
//! the bridge sent it (in the server's view of paths) and misbehaves on request.
//!
//! Flags:
//!   --exit-on-start          exit(3) immediately
//!   --crash-marker <file>    first `fake/crash` creates the file and exits(3); later ones do nothing
//!   --ignore-exit            keep running after `exit` and stdin EOF, touching --heartbeat <file>
//!   --exit-marker <file>     created when `exit` arrives after `shutdown`

use std::io::{BufReader, Write};
use std::path::PathBuf;

use indie_lsp::framing::{read_message, write_message};
use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().any(|a| a == name);
    let value = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .map(PathBuf::from)
    };
    if flag("--exit-on-start") {
        eprintln!("fake-lsp: exiting on start");
        std::process::exit(3);
    }
    let mut stdin = BufReader::new(std::io::stdin().lock());
    let mut stdout = std::io::stdout().lock();
    let mut send = |v: Value| write_message(&mut stdout, &v).expect("write");
    let mut shutdown = false;

    while let Ok(Some(msg)) = read_message(&mut stdin) {
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let id = msg.get("id").cloned();
        let params = &msg["params"];
        match (method, id) {
            ("initialize", Some(id)) => send(json!({"jsonrpc": "2.0", "id": id, "result": {
            "capabilities": {"hoverProvider": true, "definitionProvider": true,
                             "textDocumentSync": 1},
            "serverInfo": {"name": "fake-lsp"},
            "received": {
                "processId": params["processId"],
                // Prefixed so the bridge doesn't translate it back on the way out.
                "rootUri": format!("seen {}", params["rootUri"].as_str().unwrap_or("")),
                "rootPath": params["rootPath"],
                "workspaceFolder": format!("seen {}", params["workspaceFolders"][0]["uri"].as_str().unwrap_or("")),
            }}})),
            ("initialized", None) => {
                eprintln!("fake-lsp: initialized");
                send(
                    json!({"jsonrpc": "2.0", "id": 0, "method": "client/registerCapability",
                    "params": {"registrations": [{"id": "w", "method": "workspace/didChangeWatchedFiles",
                        "registerOptions": {"watchers": [{"globPattern": {"baseUri": "file:///mnt/f/Projects/My Chip", "pattern": "*.sv"}}]}}]}}),
                );
            }
            ("textDocument/didOpen", None) => {
                let td = &params["textDocument"];
                send(
                    json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {
                    "uri": td["uri"],
                    "diagnostics": [{
                        "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}},
                        "severity": 1,
                        "message": format!("open {} v{} text={:?}", td["uri"].as_str().unwrap_or(""),
                                           td["version"], td["text"].as_str().unwrap_or(""))}]}}),
                );
            }
            ("textDocument/didChange", None) => {
                let td = &params["textDocument"];
                let text = params["contentChanges"][0]["text"].as_str().unwrap_or("");
                send(
                    json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {
                    "uri": td["uri"],
                    "diagnostics": [{
                        "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}},
                        "severity": 2, "message": format!("change v{} text={text:?}", td["version"])}]}}),
                );
            }
            ("textDocument/definition", Some(id)) => {
                let uri = params["textDocument"]["uri"].as_str().unwrap_or("");
                let other = uri.replace("a.sv", "b.sv");
                let range = json!({"start": {"line": 1, "character": 2}, "end": {"line": 1, "character": 5}});
                send(json!({"jsonrpc": "2.0", "id": id, "result": [
                    {"uri": uri, "range": range},
                    {"targetUri": other, "targetRange": range, "targetSelectionRange": range}]}));
            }
            ("fake/edit", Some(id)) => {
                let uri = params["uri"].as_str().unwrap_or("");
                send(json!({"jsonrpc": "2.0", "id": id, "result": {"changes": {
                    uri: [{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
                           "newText": "file:///mnt/f/not-a-uri-but-text"}]}}}));
            }
            ("fake/hang", Some(_)) => {} // never answered
            ("fake/ping", Some(id)) => send(json!({"jsonrpc": "2.0", "id": id, "result": "pong"})),
            ("fake/stderr", None) => {
                eprintln!("fake-lsp: {}", params["line"].as_str().unwrap_or(""));
            }
            ("fake/crash", None) => {
                if let Some(marker) = value("--crash-marker")
                    && !marker.exists()
                {
                    std::fs::write(&marker, "crashed").expect("marker");
                    eprintln!("fake-lsp: crashing now");
                    std::process::exit(3);
                }
            }
            ("shutdown", Some(id)) => {
                shutdown = true;
                send(json!({"jsonrpc": "2.0", "id": id, "result": null}));
            }
            ("exit", None) => {
                if flag("--ignore-exit") {
                    heartbeat(&value("--heartbeat").expect("--heartbeat"));
                }
                if shutdown && let Some(m) = value("--exit-marker") {
                    std::fs::write(m, "clean").expect("exit marker");
                }
                std::process::exit(if shutdown { 0 } else { 1 });
            }
            ("", Some(id)) => {
                // A response from the client to the server's request.
                send(json!({"jsonrpc": "2.0", "method": "fake/gotResponse",
                    "params": {"id": id, "result": msg["result"]}}));
            }
            (_, Some(id)) => send(json!({"jsonrpc": "2.0", "id": id, "error":
                {"code": -32601, "message": format!("method not found: {method}")}})),
            _ => {}
        }
    }
}

/// Only a kill stops this.
fn heartbeat(beat: &PathBuf) -> ! {
    loop {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(beat)
            .expect("heartbeat");
        f.write_all(b".").expect("beat");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
