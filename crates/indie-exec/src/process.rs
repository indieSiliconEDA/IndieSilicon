//! Spawns a process, streams its output line by line, and enforces timeout and
//! cancellation by killing the whole process tree.

use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::ExecError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stream {
    Stdout,
    Stderr,
}

/// Receives each output line as it arrives.
pub type LineSink<'a> = &'a (dyn Fn(Stream, &str) + Sync);

/// Cooperative cancellation shared between the caller and a running process.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Output {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u128,
    pub timed_out: bool,
    pub cancelled: bool,
}

impl Output {
    pub fn success(&self) -> bool {
        self.exit_code == Some(0) && !self.timed_out && !self.cancelled
    }
}

const POLL: Duration = Duration::from_millis(15);

/// Runs `cmd` to completion. `keep_stderr_line` lets a backend drop its own noise
/// (e.g. wsl.exe's PATH translation warnings) before it reaches logs or parsers.
pub fn run_command(
    mut cmd: Command,
    timeout: Option<Duration>,
    cancel: &CancelToken,
    sink: LineSink<'_>,
    keep_stderr_line: &(dyn Fn(&str) -> bool + Sync),
) -> Result<Output, ExecError> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    prepare_for_tree_kill(&mut cmd);

    let program = cmd.get_program().to_string_lossy().into_owned();
    let start = Instant::now();
    let mut child = cmd.spawn().map_err(|source| ExecError::Spawn {
        program: program.clone(),
        source,
    })?;

    let stdout = child.stdout.take().expect("stdout piped");
    let stderr = child.stderr.take().expect("stderr piped");

    let (exit_code, timed_out, cancelled, out, err) = thread::scope(|s| {
        let out_handle = s.spawn(|| pump(stdout, Stream::Stdout, sink, &|_| true));
        let err_handle = s.spawn(|| pump(stderr, Stream::Stderr, sink, keep_stderr_line));

        let mut timed_out = false;
        let mut cancelled = false;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) => {}
                Err(_) => break None,
            }
            if cancel.is_cancelled() {
                cancelled = true;
                kill_tree(&mut child);
                break child.wait().ok();
            }
            if timeout.is_some_and(|t| start.elapsed() > t) {
                timed_out = true;
                kill_tree(&mut child);
                break child.wait().ok();
            }
            thread::sleep(POLL);
        };

        let out = out_handle.join().unwrap_or_default();
        let err = err_handle.join().unwrap_or_default();
        (
            status.and_then(|s| s.code()),
            timed_out,
            cancelled,
            out,
            err,
        )
    });

    Ok(Output {
        exit_code,
        stdout: out,
        stderr: err,
        duration_ms: start.elapsed().as_millis(),
        timed_out,
        cancelled,
    })
}

fn pump(
    reader: impl Read,
    stream: Stream,
    sink: LineSink<'_>,
    keep: &(dyn Fn(&str) -> bool + Sync),
) -> String {
    let mut reader = BufReader::new(reader);
    let mut collected = String::new();
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let line = String::from_utf8_lossy(&buf);
                let line = line.trim_end_matches(['\r', '\n']);
                if !keep(line) {
                    continue;
                }
                sink(stream, line);
                collected.push_str(line);
                collected.push('\n');
            }
        }
    }
    collected
}

/// Windows: a console program started from the desktop app (which has no console) would open a
/// console window of its own; this keeps it hidden. Use it on every `Command` not run through
/// [`run_command`], which already does this. No effect elsewhere.
pub fn hide_console(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

#[cfg(windows)]
fn prepare_for_tree_kill(cmd: &mut Command) {
    hide_console(cmd);
}

#[cfg(unix)]
fn prepare_for_tree_kill(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    // Own process group, so the whole tree can be killed with one signal.
    cmd.process_group(0);
}

#[cfg(windows)]
fn kill_tree(child: &mut Child) {
    use std::os::windows::process::CommandExt;
    let _ = Command::new("taskkill")
        .args(["/PID", &child.id().to_string(), "/T", "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .status();
    let _ = child.kill();
}

#[cfg(unix)]
fn kill_tree(child: &mut Child) {
    let _ = Command::new("kill")
        .args(["-KILL", &format!("-{}", child.id())])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn shell(script: &str) -> Command {
        if cfg!(windows) {
            let mut c = Command::new("powershell");
            c.args(["-NoProfile", "-NonInteractive", "-Command", script]);
            c
        } else {
            let mut c = Command::new("sh");
            c.args(["-c", script]);
            c
        }
    }

    #[test]
    fn streams_lines_and_exit_code() {
        let lines = Mutex::new(Vec::new());
        let sink = |s: Stream, l: &str| lines.lock().unwrap().push((s, l.to_string()));
        let script = if cfg!(windows) {
            "Write-Output one; Write-Output two; exit 3"
        } else {
            "echo one; echo two; exit 3"
        };
        let out = run_command(shell(script), None, &CancelToken::new(), &sink, &|_| true).unwrap();
        assert_eq!(out.exit_code, Some(3));
        assert!(!out.success());
        let got: Vec<_> = lines.into_inner().unwrap();
        assert_eq!(
            got,
            vec![
                (Stream::Stdout, "one".to_string()),
                (Stream::Stdout, "two".to_string())
            ]
        );
    }

    #[test]
    fn timeout_kills_process() {
        let script = if cfg!(windows) {
            "Start-Sleep -Seconds 30"
        } else {
            "sleep 30"
        };
        let start = Instant::now();
        let out = run_command(
            shell(script),
            Some(Duration::from_millis(300)),
            &CancelToken::new(),
            &|_, _| {},
            &|_| true,
        )
        .unwrap();
        assert!(out.timed_out);
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn cancel_kills_child_tree() {
        // Parent spawns a grandchild that would hold the pipes open for 30 s.
        let script = if cfg!(windows) {
            "Start-Process -NoNewWindow powershell -ArgumentList '-Command','Start-Sleep 30'; Start-Sleep 30"
        } else {
            "sleep 30 & sleep 30"
        };
        let token = CancelToken::new();
        let t2 = token.clone();
        let canceller = thread::spawn(move || {
            thread::sleep(Duration::from_millis(500));
            t2.cancel();
        });
        let start = Instant::now();
        let out = run_command(shell(script), None, &token, &|_, _| {}, &|_| true).unwrap();
        canceller.join().unwrap();
        assert!(out.cancelled);
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "took {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn filtered_stderr_lines_are_dropped() {
        let script = if cfg!(windows) {
            "[Console]::Error.WriteLine('noise'); [Console]::Error.WriteLine('real')"
        } else {
            "echo noise >&2; echo real >&2"
        };
        let out = run_command(shell(script), None, &CancelToken::new(), &|_, _| {}, &|l| {
            l != "noise"
        })
        .unwrap();
        assert_eq!(out.stderr.trim(), "real");
    }
}
