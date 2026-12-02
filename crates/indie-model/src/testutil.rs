//! A fake HTTP server on loopback for the tests. Nothing here talks to a real Ollama.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;

pub struct Req {
    pub method: String,
    pub path: String,
    pub body: String,
}

/// Serves every connection with `handler`; returns the base URL. The thread lives until the test
/// process ends.
pub fn serve(handler: impl Fn(&Req, &mut TcpStream) + Send + Sync + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let handler = Arc::new(handler);
    std::thread::spawn(move || {
        for sock in listener.incoming() {
            let Ok(mut sock) = sock else { continue };
            let handler = handler.clone();
            std::thread::spawn(move || {
                if let Some(req) = read_request(&mut sock) {
                    handler(&req, &mut sock);
                }
            });
        }
    });
    base
}

fn read_request(sock: &mut TcpStream) -> Option<Req> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = sock.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&buf).to_string();
        if let Some(split) = text.find("\r\n\r\n") {
            let head = &text[..split];
            let len = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|v| v.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            if buf.len() >= split + 4 + len {
                let mut first = head.lines().next()?.split(' ');
                return Some(Req {
                    method: first.next()?.to_string(),
                    path: first.next()?.to_string(),
                    body: text[split + 4..].to_string(),
                });
            }
        }
    }
}

pub fn respond(sock: &mut TcpStream, status: &str, body: &str) {
    let _ = write!(
        sock,
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{body}"
    );
}

/// Starts a response without a length; the body ends when the socket closes (NDJSON streams).
pub fn stream_head(sock: &mut TcpStream) {
    let _ = write!(
        sock,
        "HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\nconnection: close\r\n\r\n"
    );
    let _ = sock.flush();
}

/// A fake Ollama that has `models` (with `tools`), answers `/api/show` with `parameters`, and
/// `/api/ps` with `ps`. Returns the base URL.
pub fn fake_ollama(models: &[&str], parameters: &str, ps: &str) -> String {
    let tags = serde_json::json!({"models": models.iter().map(|m| serde_json::json!({"name": m})).collect::<Vec<_>>()});
    let show = serde_json::json!({
        "capabilities": ["completion", "tools"],
        "parameters": parameters,
        "model_info": {"qwen2.context_length": 32768},
    });
    let (tags, show, ps) = (tags.to_string(), show.to_string(), ps.to_string());
    serve(
        move |req, sock| match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/api/tags") => respond(sock, "200 OK", &tags),
            ("POST", "/api/show") => respond(sock, "200 OK", &show),
            ("GET", "/api/ps") => respond(sock, "200 OK", &ps),
            _ => respond(sock, "404 Not Found", "{}"),
        },
    )
}
