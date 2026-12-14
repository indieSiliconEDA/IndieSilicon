//! The human's integrated terminal: real PTY sessions (portable-pty; ConPTY on Windows) that
//! the webview renders with xterm.js.
//!
//! **The agent has no access to this module.** It is deliberately unconstrained, like any
//! terminal, because it is the person's shell. The agent only ever acts through the
//! allowlisted tool host in `agent.rs`; nothing here is reachable from the toolhost, the
//! orchestrator or the MCP server, and none of these commands is on any allowlist. Keeping the
//! two paths structurally separate is what makes "the agent has no raw shell" true rather than
//! just documented (CLAUDE.md, rule 4).
//!
//! - Profiles: the host shell, or on Windows a WSL distro started as
//!   `wsl.exe -d <distro> --cd <dir>` (an argument vector, never a shell string).
//! - Closing a tab kills the session's whole process tree (rule 6).
//! - `PtyManager` has no Tauri types: events go through a callback, so the tests run real
//!   processes through a real PTY.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::settings::{check_distro, wsl_distros};

/// Tauri event with terminal output, payload [`PtyEvent::Output`].
pub const PTY_OUTPUT: &str = "indie:pty-output";
/// Tauri event when a session's process ends, payload [`PtyEvent::Exit`].
pub const PTY_EXIT: &str = "indie:pty-exit";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What a session reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum PtyEvent {
    Output { id: String, data: String },
    Exit { id: String, code: Option<u32> },
}

pub type PtyEmit = Arc<dyn Fn(PtyEvent) + Send + Sync>;

/// One entry of the profile picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProfileInfo {
    /// `host` or `wsl:<distro>`.
    pub id: String,
    pub label: String,
}

/// A started session.
#[derive(Debug, Clone, Serialize)]
pub struct SpawnedPty {
    pub id: String,
    pub title: String,
}

/// Where a terminal runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Profile {
    Host,
    Wsl(String),
}

impl Profile {
    pub fn parse(id: &str) -> Result<Self, String> {
        if id == "host" {
            return Ok(Self::Host);
        }
        if let Some(distro) = id.strip_prefix("wsl:") {
            if !cfg!(windows) {
                return Err("WSL terminals exist only on Windows".into());
            }
            if distro.is_empty() {
                return Err("no WSL distro given".into());
            }
            check_distro(distro)?;
            return Ok(Self::Wsl(distro.to_string()));
        }
        Err(format!("unknown terminal profile '{id}'"))
    }

    pub fn title(&self) -> String {
        match self {
            Self::Host => host_shell_name(),
            Self::Wsl(d) => format!("wsl: {d}"),
        }
    }
}

fn host_shell_program() -> String {
    if cfg!(windows) {
        "powershell.exe".into()
    } else {
        std::env::var("SHELL")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/bin/bash".into())
    }
}

fn host_shell_name() -> String {
    let program = host_shell_program();
    Path::new(&program)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("shell")
        .to_string()
}

/// The profile picker: the host shell, plus every installed WSL distro on Windows (the
/// distro from `INDIE_WSL_DISTRO`, which the settings page sets, comes first).
pub fn profiles() -> Vec<ProfileInfo> {
    let mut out = vec![ProfileInfo {
        id: "host".into(),
        label: format!("{} (host)", host_shell_name()),
    }];
    let mut distros = wsl_distros();
    if let Ok(preferred) = std::env::var(crate::settings::ENV_WSL) {
        let preferred = preferred.trim().to_string();
        if !preferred.is_empty() {
            distros.retain(|d| *d != preferred);
            distros.insert(0, preferred);
        }
    }
    out.extend(distros.into_iter().map(|d| ProfileInfo {
        label: format!("WSL: {d}"),
        id: format!("wsl:{d}"),
    }));
    out
}

/// The `--cd` argument: the Linux path for a project that lives on a WSL disk (`\\wsl.localhost\<distro>\home\me\p`
/// becomes `/home/me/p`, so the shell starts where the files are with no translation by wsl.exe), else the Windows
/// path, which `wsl.exe --cd` translates itself (`F:\p` becomes `/mnt/f/p`).
fn wsl_cwd(distro: &str, dir: &Path) -> std::ffi::OsString {
    let simple = dunce::simplified(dir);
    let text = simple.to_string_lossy();
    if indie_exec::wsl::distro_of_path(&text).is_some()
        && let Some(linux) = indie_exec::wsl::windows_to_wsl(&text, Some(distro))
    {
        return linux.into();
    }
    simple.as_os_str().to_os_string()
}

/// The command for a profile, opened in `cwd` when given.
pub fn build_command(profile: &Profile, cwd: Option<&Path>) -> CommandBuilder {
    let mut cmd = match profile {
        Profile::Host => CommandBuilder::new(host_shell_program()),
        Profile::Wsl(distro) => {
            let mut c = CommandBuilder::new("wsl.exe");
            c.args(["-d", distro.as_str()]);
            if let Some(dir) = cwd {
                c.arg("--cd");
                c.arg(wsl_cwd(distro, dir));
            }
            c
        }
    };
    if matches!(profile, Profile::Host)
        && let Some(dir) = cwd
    {
        cmd.cwd(dunce::simplified(dir));
    }
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd
}

/// Splits bytes into the longest valid UTF-8 prefix and carries an incomplete trailing
/// character over to the next read, so a multi-byte character cut by the read buffer is not
/// replaced by U+FFFD.
#[derive(Default)]
pub struct Utf8Carry(Vec<u8>);

impl Utf8Carry {
    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.0.extend_from_slice(bytes);
        match std::str::from_utf8(&self.0) {
            Ok(s) => {
                let out = s.to_string();
                self.0.clear();
                out
            }
            Err(e) if e.error_len().is_none() => {
                // An incomplete character at the end: keep it for the next read.
                let valid = e.valid_up_to();
                let out = String::from_utf8_lossy(&self.0[..valid]).into_owned();
                self.0.drain(..valid);
                out
            }
            Err(_) => {
                let out = String::from_utf8_lossy(&self.0).into_owned();
                self.0.clear();
                out
            }
        }
    }
}

struct Session {
    writer: Mutex<Box<dyn Write + Send>>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    pid: Option<u32>,
}

/// All open sessions.
#[derive(Default)]
pub struct PtyManager {
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    next_id: AtomicU64,
}

impl PtyManager {
    pub fn spawn(
        &self,
        profile: &Profile,
        cwd: Option<&Path>,
        size: (u16, u16),
        emit: PtyEmit,
    ) -> Result<SpawnedPty, String> {
        if let Some(dir) = cwd
            && !dir.is_dir()
        {
            return Err(format!("{} is not a directory", dir.display()));
        }
        let cmd = build_command(profile, cwd);
        self.spawn_command(cmd, profile.title(), size, emit)
    }

    /// Starts `cmd` in a new PTY. Output and the end of the process go to `emit`.
    pub fn spawn_command(
        &self,
        cmd: CommandBuilder,
        title: String,
        (cols, rows): (u16, u16),
        emit: PtyEmit,
    ) -> Result<SpawnedPty, String> {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: rows.max(1),
                cols: cols.max(1),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("cannot open a terminal: {e}"))?;
        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("cannot start the shell: {e}"))?;
        drop(pair.slave);
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| format!("cannot read from the terminal: {e}"))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| format!("cannot write to the terminal: {e}"))?;

        let id = format!("pty-{}", self.next_id.fetch_add(1, Ordering::SeqCst) + 1);
        let session = Arc::new(Session {
            writer: Mutex::new(writer),
            master: Mutex::new(pair.master),
            killer: Mutex::new(child.clone_killer()),
            pid: child.process_id(),
        });
        lock(&self.sessions).insert(id.clone(), session);

        // Reads block, so each session has its own OS thread.
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let reader_id = id.clone();
        let reader_emit = emit.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            let mut carry = Utf8Carry::default();
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let data = carry.push(&buf[..n]);
                if !data.is_empty() {
                    reader_emit(PtyEvent::Output {
                        id: reader_id.clone(),
                        data,
                    });
                }
            }
            let _ = done_tx.send(());
        });

        // On Windows the reader does not see EOF until the pseudo console closes, so the
        // end of the process is detected by waiting on the child itself. The exit event is
        // sent after the reader had a moment to deliver the last output.
        let exit_id = id.clone();
        std::thread::spawn(move || {
            let code = child.wait().ok().map(|s| s.exit_code());
            let _ = done_rx.recv_timeout(Duration::from_millis(500));
            emit(PtyEvent::Exit { id: exit_id, code });
        });

        Ok(SpawnedPty { id, title })
    }

    fn session(&self, id: &str) -> Result<Arc<Session>, String> {
        lock(&self.sessions)
            .get(id)
            .cloned()
            .ok_or_else(|| format!("no terminal session '{id}'"))
    }

    pub fn write(&self, id: &str, data: &str) -> Result<(), String> {
        let session = self.session(id)?;
        let mut writer = lock(&session.writer);
        writer
            .write_all(data.as_bytes())
            .and_then(|()| writer.flush())
            .map_err(|e| format!("cannot write to the terminal: {e}"))
    }

    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> Result<(), String> {
        let session = self.session(id)?;
        lock(&session.master)
            .resize(PtySize {
                rows: rows.max(1),
                cols: cols.max(1),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("cannot resize the terminal: {e}"))
    }

    /// Ends a session and everything it started. Unknown ids are fine (already gone).
    pub fn kill(&self, id: &str) {
        let removed = lock(&self.sessions).remove(id);
        if let Some(session) = removed {
            kill_tree(&session);
        }
    }

    pub fn kill_all(&self) {
        let all: Vec<_> = lock(&self.sessions).drain().map(|(_, s)| s).collect();
        for session in all {
            kill_tree(&session);
        }
    }

    pub fn len(&self) -> usize {
        lock(&self.sessions).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Drop for PtyManager {
    /// Closing the app ends every shell it opened.
    fn drop(&mut self) {
        self.kill_all();
    }
}

/// Kills the shell and every process it started. Dropping the session afterwards closes the
/// pseudo console, which ends anything still attached to it.
fn kill_tree(session: &Session) {
    if let Some(pid) = session.pid {
        kill_process_tree(pid);
    }
    let _ = lock(&session.killer).kill();
}

#[cfg(windows)]
fn kill_process_tree(pid: u32) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(not(windows))]
fn kill_process_tree(pid: u32) {
    // The shell is a session leader, so its process group id is its pid.
    let _ = std::process::Command::new("kill")
        .args(["-KILL", "--", &format!("-{pid}")])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

// ---- Tauri commands ----------------------------------------------------------------------

#[derive(Default)]
pub struct PtyState(pub PtyManager);

fn emitter(app: AppHandle) -> PtyEmit {
    Arc::new(move |event| {
        let name = match event {
            PtyEvent::Output { .. } => PTY_OUTPUT,
            PtyEvent::Exit { .. } => PTY_EXIT,
        };
        let _ = app.emit(name, event);
    })
}

#[tauri::command]
pub async fn pty_profiles() -> Result<Vec<ProfileInfo>, String> {
    tauri::async_runtime::spawn_blocking(profiles)
        .await
        .map_err(|e| format!("background task failed: {e}"))
}

/// Opens a terminal. `profile` is `host` or `wsl:<distro>`; `cwd` is normally the project root.
#[tauri::command]
pub fn pty_spawn(
    app: AppHandle,
    state: State<'_, PtyState>,
    profile: String,
    cwd: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<SpawnedPty, String> {
    let profile = Profile::parse(&profile)?;
    state.0.spawn(
        &profile,
        cwd.as_deref().map(Path::new),
        (cols, rows),
        emitter(app),
    )
}

#[tauri::command]
pub fn pty_write(state: State<'_, PtyState>, id: String, data: String) -> Result<(), String> {
    state.0.write(&id, &data)
}

#[tauri::command]
pub fn pty_resize(
    state: State<'_, PtyState>,
    id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    state.0.resize(&id, cols, rows)
}

#[tauri::command]
pub fn pty_kill(state: State<'_, PtyState>, id: String) {
    state.0.kill(&id);
}

/// Ends every session. The webview calls it on start-up so a reloaded page does not leave
/// orphaned shells behind.
#[tauri::command]
pub fn pty_kill_all(state: State<'_, PtyState>) {
    state.0.kill_all();
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Instant;

    use super::*;

    fn collector() -> (PtyEmit, Receiver<PtyEvent>) {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        (
            Arc::new(move |e| {
                let _ = lock(&tx).send(e);
            }),
            rx,
        )
    }

    /// Collects output until the process exits (or `limit` passes). Like xterm.js, it answers
    /// the cursor position query (ESC [ 6 n) that ConPTY sends before it starts the program.
    fn run_to_exit(
        manager: &PtyManager,
        rx: &Receiver<PtyEvent>,
        limit: Duration,
    ) -> (String, Option<Option<u32>>) {
        let deadline = Instant::now() + limit;
        let mut output = String::new();
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(PtyEvent::Output { id, data }) => {
                    if data.contains("\u{1b}[6n") {
                        let _ = manager.write(&id, "\u{1b}[1;1R");
                    }
                    output.push_str(&data);
                }
                Ok(PtyEvent::Exit { code, .. }) => return (output, Some(code)),
                Err(_) => break,
            }
        }
        (output, None)
    }

    fn echo_command(word: &str) -> CommandBuilder {
        if cfg!(windows) {
            let mut c = CommandBuilder::new("cmd.exe");
            c.args(["/c", "echo", word]);
            c
        } else {
            let mut c = CommandBuilder::new("sh");
            c.args(["-c", &format!("echo {word}")]);
            c
        }
    }

    fn sleeper() -> CommandBuilder {
        if cfg!(windows) {
            let mut c = CommandBuilder::new("cmd.exe");
            c.args(["/c", "ping", "-n", "60", "127.0.0.1"]);
            c
        } else {
            let mut c = CommandBuilder::new("sh");
            c.args(["-c", "sleep 60"]);
            c
        }
    }

    #[test]
    fn a_command_runs_in_a_pty_and_its_output_and_exit_arrive() {
        let manager = PtyManager::default();
        let (emit, rx) = collector();
        let spawned = manager
            .spawn_command(echo_command("hello-from-pty"), "t".into(), (80, 24), emit)
            .unwrap();
        let (output, exit) = run_to_exit(&manager, &rx, Duration::from_secs(20));
        assert!(output.contains("hello-from-pty"), "output was {output:?}");
        assert_eq!(exit, Some(Some(0)));
        assert!(spawned.id.starts_with("pty-"));
        manager.kill(&spawned.id);
        assert!(manager.is_empty());
    }

    #[test]
    fn kill_ends_a_long_running_command_quickly() {
        let manager = PtyManager::default();
        let (emit, rx) = collector();
        let spawned = manager
            .spawn_command(sleeper(), "t".into(), (80, 24), emit)
            .unwrap();
        // The session accepts input and resizes while it runs.
        manager.write(&spawned.id, "x").unwrap();
        manager.resize(&spawned.id, 100, 30).unwrap();
        let started = Instant::now();
        manager.kill(&spawned.id);
        let (_, exit) = run_to_exit(&manager, &rx, Duration::from_secs(20));
        assert!(exit.is_some(), "the process did not end after kill");
        assert!(started.elapsed() < Duration::from_secs(15));
        // The session is gone.
        assert!(manager.write(&spawned.id, "x").is_err());
        manager.kill(&spawned.id); // killing again is fine
    }

    #[test]
    fn kill_all_ends_every_session() {
        let manager = PtyManager::default();
        let (emit, rx) = collector();
        for _ in 0..2 {
            manager
                .spawn_command(sleeper(), "t".into(), (80, 24), emit.clone())
                .unwrap();
        }
        assert_eq!(manager.len(), 2);
        manager.kill_all();
        assert!(manager.is_empty());
        for _ in 0..2 {
            assert!(
                run_to_exit(&manager, &rx, Duration::from_secs(20))
                    .1
                    .is_some()
            );
        }
    }

    #[test]
    fn host_terminals_open_in_the_given_directory_and_reject_missing_ones() {
        let manager = PtyManager::default();
        let (emit, _rx) = collector();
        let missing = Path::new("definitely/not/a/dir");
        let err = manager
            .spawn(&Profile::Host, Some(missing), (80, 24), emit)
            .unwrap_err();
        assert!(err.contains("not a directory"), "{err}");

        let tmp = tempfile::tempdir().unwrap();
        let cmd = build_command(&Profile::Host, Some(tmp.path()));
        assert_eq!(
            cmd.get_cwd().map(|c| c.to_string_lossy().into_owned()),
            Some(dunce::simplified(tmp.path()).to_string_lossy().into_owned())
        );
    }

    #[test]
    fn a_shell_for_a_project_inside_the_engine_starts_in_its_linux_directory() {
        let unc = Path::new(r"\\wsl.localhost\indie-engine-1\home\indie\reflex-s1");
        assert_eq!(
            wsl_cwd("indie-engine-1", unc),
            std::ffi::OsString::from("/home/indie/reflex-s1")
        );
        let verbatim = Path::new(r"\\?\UNC\wsl.localhost\indie-engine-1\home\indie\reflex-s1");
        assert_eq!(
            wsl_cwd("indie-engine-1", verbatim),
            std::ffi::OsString::from("/home/indie/reflex-s1")
        );
        // A project on a Windows drive, or on another distro, is left for wsl.exe to translate.
        let drive = Path::new(r"F:\Projects\chip");
        assert_eq!(
            wsl_cwd("indie-engine-1", drive),
            std::ffi::OsString::from(dunce::simplified(drive))
        );
        assert_eq!(
            wsl_cwd("Ubuntu", unc),
            std::ffi::OsString::from(dunce::simplified(unc))
        );
    }

    #[test]
    fn profile_ids_are_parsed_strictly() {
        assert_eq!(Profile::parse("host"), Ok(Profile::Host));
        assert!(Profile::parse("bash").is_err());
        assert!(Profile::parse("wsl:").is_err());
        assert!(Profile::parse("wsl:-e").is_err());
        if cfg!(windows) {
            assert_eq!(
                Profile::parse("wsl:Ubuntu-22.04"),
                Ok(Profile::Wsl("Ubuntu-22.04".into()))
            );
        } else {
            assert!(Profile::parse("wsl:Ubuntu").is_err());
        }
    }

    #[test]
    fn the_wsl_command_is_an_argument_vector() {
        let cmd = build_command(
            &Profile::Wsl("Ubuntu".into()),
            Some(Path::new(if cfg!(windows) {
                r"C:\proj dir"
            } else {
                "/proj dir"
            })),
        );
        let argv: Vec<String> = cmd
            .get_argv()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(argv[0], "wsl.exe");
        assert_eq!(&argv[1..4], ["-d", "Ubuntu", "--cd"]);
        // The directory stays one argument even with a space, and no shell is involved.
        assert_eq!(argv.len(), 5);
        assert!(argv[4].ends_with("proj dir"));
        assert!(!argv.iter().any(|a| a == "bash" || a == "-c" || a == "--"));
    }

    #[test]
    fn profiles_always_start_with_the_host_shell() {
        let p = profiles();
        assert_eq!(p[0].id, "host");
        assert!(p[0].label.ends_with("(host)"));
        assert!(p.iter().skip(1).all(|x| x.id.starts_with("wsl:")));
    }

    #[test]
    fn utf8_split_across_reads_is_kept_whole() {
        let mut carry = Utf8Carry::default();
        let bytes = "a→b".as_bytes(); // the arrow is 3 bytes
        assert_eq!(carry.push(&bytes[..2]), "a");
        assert_eq!(carry.push(&bytes[2..3]), "");
        assert_eq!(carry.push(&bytes[3..]), "→b");
        // Invalid bytes are replaced, not carried forever.
        assert_eq!(carry.push(&[0xff, b'x']), "\u{fffd}x");
        assert_eq!(carry.push(b"ok"), "ok");
    }
}
