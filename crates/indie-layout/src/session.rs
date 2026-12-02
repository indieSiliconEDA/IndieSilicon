//! A connection to the bridge macro, and the KLayout process behind it when we started it.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::protocol::{
    BoxArg, Command as Cmd, Event, HighlightInfo, LayoutInfo, MarkerInfo, PingInfo, RdbInfo,
    Request, ScreenshotInfo, Viewport,
};
use crate::scripts::{BRIDGE_SCRIPT, write_script};
use crate::{CancelToken, KLayout, LayoutError};

const POLL: Duration = Duration::from_millis(50);

#[derive(Debug, Clone)]
pub struct LaunchOptions {
    /// No window (`-zz`): for tests and machines without a display. Commands behave the same,
    /// except that there is no selection event.
    pub headless: bool,
    /// How long to wait for the bridge to announce its port.
    pub startup_timeout: Duration,
    /// Timeout of every command.
    pub call_timeout: Duration,
    pub cancel: CancelToken,
}

impl Default for LaunchOptions {
    fn default() -> Self {
        Self {
            headless: false,
            startup_timeout: Duration::from_secs(30),
            call_timeout: Duration::from_secs(10),
            cancel: CancelToken::new(),
        }
    }
}

/// A live bridge connection. Dropping it kills KLayout (and its process tree) if this session
/// started it.
pub struct Session {
    stream: TcpStream,
    buf: Vec<u8>,
    next_id: u64,
    events: VecDeque<Event>,
    call_timeout: Duration,
    cancel: CancelToken,
    child: Option<Child>,
    klayout: Option<KLayout>,
    port: u16,
    closed: bool,
    // Declared last: removed after the process is gone.
    _dir: Option<tempfile::TempDir>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("port", &self.port)
            .field("pid", &self.pid())
            .finish()
    }
}

impl KLayout {
    /// Starts KLayout with the bridge macro and connects to it. `gds` (and `lyp`) are loaded
    /// by KLayout itself; without them an empty window opens and [`Session::open`] loads later.
    pub fn launch(
        &self,
        gds: Option<&Path>,
        lyp: Option<&Path>,
        opts: &LaunchOptions,
    ) -> Result<Session, LayoutError> {
        if let Some(g) = gds
            && !g.is_file()
        {
            return Err(LayoutError::Invalid(format!(
                "no such layout file: {}",
                g.display()
            )));
        }
        if let Some(l) = lyp
            && !l.is_file()
        {
            return Err(LayoutError::Invalid(format!(
                "no such layer properties file: {}",
                l.display()
            )));
        }
        let dir = tempfile::Builder::new()
            .prefix("indie-klayout-")
            .tempdir()
            .map_err(|e| LayoutError::io("creating a temporary folder", e))?;
        let script = write_script(dir.path(), "indie_bridge.py", BRIDGE_SCRIPT)?;
        let port_file = dir.path().join("port.json");
        let bridge_log = dir.path().join("bridge.log");
        let process_log = dir.path().join("klayout.log");
        let token = new_token()?;

        let mut args: Vec<String> = Vec::new();
        if opts.headless {
            args.extend(["-zz", "-nc", "-rx", "-r"].map(String::from));
            args.push(self.host_path(&script)?);
        } else {
            args.extend(["-nc", "-rx"].map(String::from));
            if let Some(l) = lyp {
                args.push("-l".into());
                args.push(self.host_path(l)?);
            }
            // -rm, not -rr: a macro started with -rr waits for KLayout's modal "Tip" dialogs.
            args.push("-rm".into());
            args.push(self.host_path(&script)?);
            if let Some(g) = gds {
                args.push(self.host_path(g)?);
            }
        }
        let mut env: Vec<(&str, String)> = vec![
            ("INDIE_BRIDGE_TOKEN", token.clone()),
            ("INDIE_BRIDGE_PORT_FILE", self.host_path(&port_file)?),
            ("INDIE_BRIDGE_LOG", self.host_path(&bridge_log)?),
        ];
        if opts.headless {
            env.push(("INDIE_BRIDGE_HEADLESS", "1".into()));
        }

        let mut cmd = self.command(&args, &env);
        let log = File::create(&process_log)
            .map_err(|e| LayoutError::io(format!("creating {}", process_log.display()), e))?;
        let log2 = log
            .try_clone()
            .map_err(|e| LayoutError::io("duplicating the log handle", e))?;
        cmd.stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(log2));
        prepare_for_tree_kill(&mut cmd);
        let mut child = cmd.spawn().map_err(|source| LayoutError::Spawn {
            program: self.program.display().to_string(),
            source,
        })?;

        let tail = || log_tail(&[&bridge_log, &process_log]);
        let deadline = Instant::now() + opts.startup_timeout;
        let port = loop {
            if opts.cancel.is_cancelled() {
                kill_tree(&mut child);
                return Err(LayoutError::Cancelled);
            }
            if let Ok(Some(status)) = child.try_wait() {
                return Err(LayoutError::ExitedEarly {
                    status: status.to_string(),
                    log: tail(),
                });
            }
            if let Some(p) = read_port_file(&port_file) {
                break p;
            }
            if Instant::now() >= deadline {
                kill_tree(&mut child);
                return Err(LayoutError::StartupTimeout {
                    secs: opts.startup_timeout.as_secs(),
                    log: tail(),
                });
            }
            std::thread::sleep(Duration::from_millis(10));
        };

        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let mut session = match Session::connect_with(addr, &token, opts.call_timeout, &opts.cancel)
        {
            Ok(s) => s,
            Err(e) => {
                kill_tree(&mut child);
                return Err(match e {
                    LayoutError::Disconnected => LayoutError::ExitedEarly {
                        status: "connection closed".into(),
                        log: tail(),
                    },
                    other => other,
                });
            }
        };
        session.child = Some(child);
        session.klayout = Some(self.clone());
        session._dir = Some(dir);
        if opts.headless
            && let Some(g) = gds
        {
            session.open(g, lyp)?;
        }
        Ok(session)
    }
}

impl Session {
    /// Connects to a bridge that is already running (for example a fake one in tests).
    pub fn connect(
        addr: SocketAddr,
        token: &str,
        call_timeout: Duration,
    ) -> Result<Session, LayoutError> {
        Self::connect_with(addr, token, call_timeout, &CancelToken::new())
    }

    fn connect_with(
        addr: SocketAddr,
        token: &str,
        call_timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<Session, LayoutError> {
        if !addr.ip().is_loopback() {
            return Err(LayoutError::Invalid(
                "the bridge only accepts loopback addresses".into(),
            ));
        }
        let stream = TcpStream::connect_timeout(&addr, call_timeout)
            .map_err(|e| LayoutError::io(format!("connecting to {addr}"), e))?;
        let _ = stream.set_nodelay(true);
        stream
            .set_read_timeout(Some(POLL))
            .and_then(|_| stream.set_write_timeout(Some(Duration::from_secs(5))))
            .map_err(|e| LayoutError::io("configuring the connection", e))?;
        let mut s = Session {
            stream,
            buf: Vec::new(),
            next_id: 1,
            events: VecDeque::new(),
            call_timeout,
            cancel: cancel.clone(),
            child: None,
            klayout: None,
            port: addr.port(),
            closed: false,
            _dir: None,
        };
        let _: Value = s.call(&Cmd::Hello {
            token: token.to_string(),
        })?;
        Ok(s)
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Replaces the timeout of subsequent commands.
    pub fn set_call_timeout(&mut self, t: Duration) {
        self.call_timeout = t;
    }

    // ---- typed commands ------------------------------------------------------------

    pub fn ping(&mut self) -> Result<PingInfo, LayoutError> {
        self.call(&Cmd::Ping)
    }

    pub fn info(&mut self) -> Result<LayoutInfo, LayoutError> {
        self.call(&Cmd::Info)
    }

    pub fn open(&mut self, path: &Path, lyp: Option<&Path>) -> Result<LayoutInfo, LayoutError> {
        let path = self.path_arg(path)?;
        let lyp = lyp.map(|l| self.path_arg(l)).transpose()?;
        self.call(&Cmd::Open { path, lyp })
    }

    pub fn zoom(&mut self, area: BoxArg) -> Result<Viewport, LayoutError> {
        self.call(&Cmd::Zoom(area))
    }

    pub fn zoom_fit(&mut self) -> Result<Viewport, LayoutError> {
        self.call(&Cmd::ZoomFit)
    }

    /// Loads a KLayout report database (`.lyrdb`, DRC markers) into the current view.
    pub fn load_rdb(&mut self, path: &Path) -> Result<RdbInfo, LayoutError> {
        let path = self.path_arg(path)?;
        self.call(&Cmd::LoadRdb { path })
    }

    /// Zooms to marker `index` of `category` (dotted path such as `space.m1`) and highlights it.
    pub fn select_marker(
        &mut self,
        category: &str,
        index: u32,
        rdb: Option<u32>,
    ) -> Result<MarkerInfo, LayoutError> {
        self.call(&Cmd::SelectMarker {
            category: category.to_string(),
            index,
            rdb,
        })
    }

    /// Draws a colored rectangle (`color` is `#rrggbb`, default red). `clear` removes earlier
    /// highlights first.
    pub fn highlight_box(
        &mut self,
        area: BoxArg,
        color: Option<&str>,
        clear: bool,
    ) -> Result<HighlightInfo, LayoutError> {
        self.call(&Cmd::HighlightBox {
            area,
            color: color.map(str::to_string),
            clear,
        })
    }

    pub fn clear_highlights(&mut self) -> Result<(), LayoutError> {
        let _: Value = self.call(&Cmd::ClearHighlights)?;
        Ok(())
    }

    /// Renders the current view to a PNG.
    pub fn screenshot(
        &mut self,
        path: &Path,
        w: u32,
        h: u32,
    ) -> Result<ScreenshotInfo, LayoutError> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|e| LayoutError::io(format!("creating {}", parent.display()), e))?;
        }
        let path = self.path_arg(path)?;
        self.call(&Cmd::Screenshot { path, w, h })
    }

    // ---- events --------------------------------------------------------------------

    /// Waits up to `timeout` for the next event. `Closed` is also returned (once) when
    /// KLayout goes away without announcing it.
    pub fn wait_event(&mut self, timeout: Duration) -> Result<Option<Event>, LayoutError> {
        if let Some(e) = self.events.pop_front() {
            return Ok(Some(e));
        }
        let deadline = Instant::now() + timeout;
        loop {
            match self.read_message(deadline) {
                Ok(Some(msg)) => {
                    self.absorb(&msg);
                    if let Some(e) = self.events.pop_front() {
                        return Ok(Some(e));
                    }
                }
                Ok(None) => return Ok(None),
                Err(LayoutError::Disconnected | LayoutError::Exited(_)) if !self.closed => {
                    self.closed = true;
                    return Ok(Some(Event::Closed));
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Events received so far, without waiting.
    pub fn take_events(&mut self) -> Vec<Event> {
        self.events.drain(..).collect()
    }

    /// True while the KLayout process we started is running (always true for attached sessions).
    pub fn is_running(&mut self) -> bool {
        match self.child.as_mut() {
            Some(c) => matches!(c.try_wait(), Ok(None)),
            None => !self.closed,
        }
    }

    // ---- shutdown --------------------------------------------------------------------

    /// Asks KLayout to quit and waits briefly; kills the process tree if it doesn't.
    pub fn close(mut self) {
        self.call_timeout = Duration::from_secs(2);
        let _: Result<Value, _> = self.call(&Cmd::Quit);
        if let Some(c) = self.child.as_mut() {
            let end = Instant::now() + Duration::from_secs(3);
            while Instant::now() < end {
                if !matches!(c.try_wait(), Ok(None)) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        // Drop kills whatever is left.
    }

    // ---- plumbing --------------------------------------------------------------------

    fn path_arg(&self, p: &Path) -> Result<String, LayoutError> {
        match &self.klayout {
            Some(k) => k.host_path(p),
            None => Ok(match dunce::canonicalize(p) {
                Ok(a) => a,
                Err(_) => std::path::absolute(p)
                    .map_err(|e| LayoutError::io(format!("resolving {}", p.display()), e))?,
            }
            .to_string_lossy()
            .into_owned()),
        }
    }

    fn call<T: DeserializeOwned>(&mut self, cmd: &Cmd) -> Result<T, LayoutError> {
        let name = cmd.name();
        let id = self.next_id;
        self.next_id += 1;
        let mut line = serde_json::to_string(&Request { id, command: cmd })
            .map_err(|e| LayoutError::Protocol(e.to_string()))?;
        line.push('\n');
        self.stream
            .write_all(line.as_bytes())
            .map_err(|e| match e.kind() {
                ErrorKind::BrokenPipe
                | ErrorKind::ConnectionReset
                | ErrorKind::ConnectionAborted => LayoutError::Disconnected,
                _ => LayoutError::io(format!("sending `{name}`"), e),
            })?;
        let deadline = Instant::now() + self.call_timeout;
        loop {
            let Some(msg) = self.read_message(deadline)? else {
                return Err(LayoutError::Timeout {
                    command: name,
                    secs: self.call_timeout.as_secs().max(1),
                });
            };
            if msg.get("event").is_some() {
                self.absorb(&msg);
                continue;
            }
            match msg.get("id").and_then(Value::as_u64) {
                Some(got) if got == id => {
                    if msg.get("ok").and_then(Value::as_bool) != Some(true) {
                        let message = msg
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("unspecified error")
                            .to_string();
                        return Err(LayoutError::Remote {
                            command: name,
                            message,
                        });
                    }
                    return serde_json::from_value(msg)
                        .map_err(|e| LayoutError::Protocol(format!("reply to `{name}`: {e}")));
                }
                // A late reply to a call that already timed out.
                Some(got) if got < id => continue,
                _ => {
                    return Err(LayoutError::Protocol(format!(
                        "unexpected message while waiting for `{name}`: {msg}"
                    )));
                }
            }
        }
    }

    fn absorb(&mut self, msg: &Value) {
        if msg.get("event").is_none() {
            return;
        }
        // Unknown event kinds are ignored so a newer macro doesn't break an older client.
        if let Ok(e) = serde_json::from_value::<Event>(msg.clone()) {
            if e == Event::Closed {
                self.closed = true;
            }
            self.events.push_back(e);
        }
    }

    /// The next JSON message, or `None` at the deadline.
    fn read_message(&mut self, deadline: Instant) -> Result<Option<Value>, LayoutError> {
        let mut tmp = [0u8; 8192];
        loop {
            if let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=pos).collect();
                let text = String::from_utf8_lossy(&line);
                let text = text.trim();
                if text.is_empty() {
                    continue;
                }
                return serde_json::from_str(text)
                    .map(Some)
                    .map_err(|e| LayoutError::Protocol(format!("invalid JSON from KLayout: {e}")));
            }
            if self.cancel.is_cancelled() {
                return Err(LayoutError::Cancelled);
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            match self.stream.read(&mut tmp) {
                Ok(0) => return Err(LayoutError::Disconnected),
                Ok(n) => self.buf.extend_from_slice(&tmp[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    if let Some(c) = self.child.as_mut()
                        && let Ok(Some(status)) = c.try_wait()
                    {
                        return Err(LayoutError::Exited(status.to_string()));
                    }
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
                    ) =>
                {
                    return Err(LayoutError::Disconnected);
                }
                Err(e) => return Err(LayoutError::io("reading from KLayout", e)),
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            kill_tree(&mut child);
        }
    }
}

fn new_token() -> Result<String, LayoutError> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b)
        .map_err(|e| LayoutError::Invalid(format!("no secure random numbers available: {e}")))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn read_port_file(path: &Path) -> Option<u16> {
    let text = std::fs::read_to_string(path).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    u16::try_from(v.get("port")?.as_u64()?)
        .ok()
        .filter(|p| *p != 0)
}

fn log_tail(files: &[&PathBuf]) -> String {
    let mut out = String::new();
    for f in files {
        if let Ok(t) = std::fs::read_to_string(f) {
            let t = t.trim();
            if !t.is_empty() {
                let lines: Vec<&str> = t.lines().collect();
                let from = lines.len().saturating_sub(15);
                out.push_str("\n  ");
                out.push_str(&lines[from..].join("\n  "));
            }
        }
    }
    if out.is_empty() {
        out
    } else {
        format!(". KLayout said:{out}")
    }
}

#[cfg(windows)]
fn prepare_for_tree_kill(_cmd: &mut Command) {}

#[cfg(unix)]
fn prepare_for_tree_kill(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    // Own process group, so the whole tree can be killed with one signal.
    cmd.process_group(0);
}

#[cfg(windows)]
pub(crate) fn kill_tree(child: &mut Child) {
    use std::os::windows::process::CommandExt;
    let _ = Command::new("taskkill")
        .args(["/PID", &child.id().to_string(), "/T", "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .status();
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(unix)]
pub(crate) fn kill_tree(child: &mut Child) {
    let _ = Command::new("kill")
        .args(["-KILL", &format!("-{}", child.id())])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests;
