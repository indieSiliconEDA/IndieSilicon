//! A fake bridge server for tests (no KLayout needed): used by this crate's tests and, with the
//! `test-util` feature, by the app's mocked-session tests.

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use crate::Session;

pub const TOKEN: &str = "s3cret";

pub enum Reply {
    /// Send this JSON line.
    Send(Value),
    /// Wait, then continue with the next reply.
    Sleep(u64),
    /// Close the connection.
    Close,
}

pub type Handler = Box<dyn Fn(&Value) -> Vec<Reply> + Send>;

pub struct Fake {
    pub addr: SocketAddr,
    pub requests: Arc<Mutex<Vec<Value>>>,
}

/// Accepts one connection. The first line must be `hello` with the right token, otherwise the
/// connection is closed, like the real macro does.
pub fn fake(handler: Handler) -> Fake {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = requests.clone();
    thread::spawn(move || {
        let Ok((stream, _)) = listener.accept() else {
            return;
        };
        let mut out = stream.try_clone().unwrap();
        let mut lines = BufReader::new(stream).lines();
        let mut authed = false;
        while let Some(Ok(line)) = lines.next() {
            let req: Value = serde_json::from_str(&line).unwrap();
            log.lock().unwrap().push(req.clone());
            if !authed {
                if req["cmd"] != "hello" || req["token"] != TOKEN {
                    return;
                }
                authed = true;
                let ok = json!({"id": req["id"], "ok": true, "protocol": 1});
                writeln!(out, "{ok}").unwrap();
                continue;
            }
            for r in handler(&req) {
                match r {
                    Reply::Send(v) => {
                        if writeln!(out, "{v}").is_err() {
                            return;
                        }
                    }
                    Reply::Sleep(ms) => thread::sleep(Duration::from_millis(ms)),
                    Reply::Close => return,
                }
            }
        }
    });
    Fake { addr, requests }
}

pub fn ok(req: &Value, extra: Value) -> Reply {
    let mut v = json!({"id": req["id"], "ok": true});
    for (k, val) in extra.as_object().unwrap() {
        v[k] = val.clone();
    }
    Reply::Send(v)
}

pub fn connect(f: &Fake) -> Session {
    Session::connect(f.addr, TOKEN, Duration::from_millis(600)).unwrap()
}
