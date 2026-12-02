//! `indie mcp` as a real process: stdout must carry only JSON-RPC frames, and the tools are
//! the real `IndieToolHost` ones. Offline; the tool-running test is `#[ignore]`.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

fn indie() -> Command {
    Command::new(env!("CARGO_BIN_EXE_indie"))
}

fn counter(tmp: &Path) -> PathBuf {
    let out = indie()
        .arg("-C")
        .arg(tmp)
        .args(["new", "chip"])
        .output()
        .unwrap();
    assert!(out.status.success());
    tmp.join("chip")
}

/// Starts `indie -C <dir> mcp` and sends `requests` (one per line) plus one line of garbage.
/// It waits until every request has been answered (the server cancels running calls when
/// stdin closes, so stdin stays open until then), then closes stdin and returns the parsed
/// stdout frames and stderr. Panics if any stdout line is not a JSON-RPC 2.0 message.
fn session(dir: &Path, requests: &[Value]) -> (Vec<Value>, String) {
    let mut child = indie()
        .arg("-C")
        .arg(dir)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    for r in requests {
        writeln!(stdin, "{r}").unwrap();
    }
    stdin
        .write_all(
            b"not json at all
",
        )
        .unwrap();
    stdin.flush().unwrap();

    let expected = requests.iter().filter(|r| r.get("id").is_some()).count() + 1;
    let mut frames = Vec::new();
    while frames.len() < expected {
        let line = rx
            .recv_timeout(Duration::from_secs(120))
            .expect("server did not answer every request");
        let v: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"));
        assert_eq!(v["jsonrpc"], "2.0", "{line}");
        assert!(
            v.get("result").is_some() || v.get("error").is_some(),
            "{line}"
        );
        frames.push(v);
    }
    drop(stdin);
    let status = child.wait().unwrap();
    // Nothing may follow the answers: every remaining line must also be a frame.
    for line in rx.try_iter() {
        let v: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"));
        assert_eq!(v["jsonrpc"], "2.0", "{line}");
        frames.push(v);
    }
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert!(status.success(), "{stderr}");
    (frames, stderr)
}

fn by_id(frames: &[Value], id: i64) -> &Value {
    frames
        .iter()
        .find(|f| f["id"] == json!(id))
        .unwrap_or_else(|| panic!("no response for id {id}"))
}

fn req(id: i64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn call(id: i64, name: &str, args: Value) -> Value {
    req(id, "tools/call", json!({"name": name, "arguments": args}))
}

#[test]
fn serves_the_real_tools_and_keeps_stdout_clean() {
    let tmp = tempfile::tempdir().unwrap();
    let proj = counter(tmp.path());
    let (frames, stderr) = session(
        &proj,
        &[
            req(1, "initialize", json!({"protocolVersion": "2025-06-18"})),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            req(2, "tools/list", json!({})),
            call(3, "project_info", json!({})),
            call(4, "list_files", json!({})),
            call(5, "read_file", json!({"path": "../../etc/passwd"})),
            call(6, "rm_rf", json!({})),
            call(
                7,
                "propose_edit",
                json!({"path": "rtl/counter.v", "new_content": "module x; endmodule", "rationale": "test"}),
            ),
        ],
    );
    assert_eq!(by_id(&frames, 1)["result"]["serverInfo"]["name"], "indie");

    let tools = by_id(&frames, 2)["result"]["tools"]
        .as_array()
        .unwrap()
        .clone();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    for expected in [
        "project_info",
        "list_files",
        "read_file",
        "search",
        "read_run",
        "lint",
        "simulate",
        "synthesize",
        "propose_edit",
    ] {
        assert!(names.contains(&expected), "missing {expected}: {names:?}");
    }

    let info = by_id(&frames, 3);
    assert_eq!(info["result"]["isError"], false, "{info}");
    assert!(
        !info["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .is_empty()
    );

    assert_eq!(by_id(&frames, 4)["result"]["isError"], false);
    // Escaping the project root is a tool error, not a leak.
    assert_eq!(by_id(&frames, 5)["result"]["isError"], true);
    // Undeclared tool: protocol error.
    assert_eq!(by_id(&frames, 6)["error"]["code"], -32602);
    // The stray non-JSON line got a parse error frame, not stdout noise.
    assert!(frames.iter().any(|f| f["error"]["code"] == -32700));
    // Logs went to stderr.
    assert!(stderr.contains("serving"), "{stderr}");

    // propose_edit returns text and never writes.
    let proposal = by_id(&frames, 7);
    assert!(proposal["result"].get("structuredContent").is_none());
    assert!(proposal["result"]["content"][0]["text"].is_string());
}

#[test]
fn a_bad_project_dir_fails_before_writing_anything_to_stdout() {
    let tmp = tempfile::tempdir().unwrap();
    let out = indie()
        .arg("-C")
        .arg(tmp.path().join("nope"))
        .arg("mcp")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        out.stdout.is_empty(),
        "stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(!out.stderr.is_empty());
}

/// Needs Verilator (WSL on this machine) and Icarus. Runs `lint` and `simulate` on a fresh
/// counter project through the MCP server and checks the isError convention.
#[test]
#[ignore = "needs real EDA tools"]
fn lint_and_simulate_run_through_mcp() {
    let tmp = tempfile::tempdir().unwrap();
    let proj = counter(tmp.path());
    let (frames, _) = session(
        &proj,
        &[call(1, "lint", json!({})), call(2, "simulate", json!({}))],
    );
    for id in [1, 2] {
        let r = by_id(&frames, id);
        assert_eq!(r["result"]["isError"], false, "{r}");
        assert_eq!(r["result"]["structuredContent"]["ok"], true, "{r}");
    }
}
