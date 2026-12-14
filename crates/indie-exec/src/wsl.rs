//! Runs Linux tools inside a WSL2 distro (Windows hosts only), ADR-002.
//!
//! Always `wsl.exe -d <distro> --cd <dir> -e <program> <args...>`. The `-e` form execs the
//! program directly. `wsl.exe -- bash -c "..."` re-parses the command line through a shell
//! and silently loses quoting, so it is never used.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::process::{CancelToken, run_command};
use crate::{Backend, BackendKind, ExecError};

/// Distros that exist for Docker Desktop's own use and can't run user tools.
const IGNORED_DISTROS: &[&str] = &["docker-desktop", "docker-desktop-data"];

#[derive(Debug, Clone)]
pub struct WslBackend {
    distro: Option<String>,
}

impl WslBackend {
    /// Picks the distro for work that is not tied to a project: [`pick_distro`] without a project path.
    pub fn detect() -> Self {
        Self::detect_for(None)
    }

    /// Picks the distro for a project: the one the project's files live on (`\\wsl.localhost\<distro>\...`), else
    /// `INDIE_WSL_DISTRO`, else the engine recorded in `engine.json`, else the first usable installed distro.
    pub fn detect_for(project: Option<&Path>) -> Self {
        if !cfg!(windows) {
            return Self { distro: None };
        }
        let on_disk = project.and_then(|p| distro_of_path(&p.to_string_lossy()));
        let env = std::env::var("INDIE_WSL_DISTRO").ok();
        let engine = crate::native::default_tools_dir().and_then(|d| engine_distro(&d));
        // The slow part (a `wsl.exe` call) only runs when nothing above already decides.
        let installed = if on_disk.is_some() || env.as_deref().is_some_and(|e| !e.trim().is_empty())
        {
            Vec::new()
        } else {
            list_distros()
        };
        Self {
            distro: pick_distro(
                on_disk.as_deref(),
                env.as_deref(),
                engine.as_deref(),
                &installed,
            ),
        }
    }

    pub fn with_distro(distro: impl Into<String>) -> Self {
        Self {
            distro: Some(distro.into()),
        }
    }

    pub fn distro(&self) -> Option<&str> {
        self.distro.as_deref()
    }

    fn base_command(&self) -> Command {
        let mut cmd = Command::new("wsl.exe");
        // Makes wsl.exe's own messages UTF-8 instead of UTF-16.
        cmd.env("WSL_UTF8", "1");
        if let Some(d) = &self.distro {
            cmd.args(["-d", d]);
        }
        cmd
    }
}

/// Chooses the distro that runs the tools. In order: the distro a project's files live on (its tools must see
/// them, so nothing else can work), the explicit `INDIE_WSL_DISTRO`, the engine recorded by `indie setup` (only
/// while it is still installed; a plain `Ubuntu` next to it never wins), then the first usable installed distro.
pub fn pick_distro(
    on_disk: Option<&str>,
    env: Option<&str>,
    engine: Option<&str>,
    installed: &[String],
) -> Option<String> {
    let usable = |d: &&String| !IGNORED_DISTROS.contains(&d.as_str());
    if let Some(d) = on_disk.map(str::trim).filter(|d| !d.is_empty()) {
        return Some(d.to_string());
    }
    if let Some(d) = env.map(str::trim).filter(|d| !d.is_empty()) {
        return Some(d.to_string());
    }
    if let Some(e) = engine
        && let Some(hit) = installed.iter().find(|d| d.eq_ignore_ascii_case(e))
    {
        return Some(hit.clone());
    }
    installed.iter().find(usable).cloned()
}

/// The WSL engine `indie setup` recorded as current in `<tools dir>/engine.json`, if any.
pub fn engine_distro(tools_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(tools_dir.join("engine.json")).ok()?;
    let rec: serde_json::Value = serde_json::from_str(&text).ok()?;
    let cur = rec.get("current")?;
    (cur.get("kind")?.as_str()? == "wsl")
        .then(|| cur.get("name")?.as_str().map(str::to_string))
        .flatten()
        .filter(|n| !n.trim().is_empty())
}

/// `\\wsl.localhost\<distro>\...`, `\\wsl$\<distro>\...` and their verbatim `\\?\UNC\` forms (what
/// `canonicalize` returns) name the distro whose disk holds the path. Any other path is not on a WSL disk.
pub fn distro_of_path(path: &str) -> Option<String> {
    let p = path.replace('/', "\\");
    let p = p
        .strip_prefix(r"\\?\UNC\")
        .map_or(p.clone(), |r| format!(r"\\{r}"));
    let rest = p.strip_prefix(r"\\")?;
    let (host, tail) = rest.split_once('\\')?;
    if !(host.eq_ignore_ascii_case("wsl.localhost") || host.eq_ignore_ascii_case("wsl$")) {
        return None;
    }
    let distro = tail.split('\\').next().filter(|d| !d.is_empty())?;
    Some(distro.to_string())
}

/// Where an engine path lives: the distro and the Linux path inside it. `None` for a path on a Windows drive.
pub fn engine_location(path: &str) -> Option<(String, String)> {
    let distro = distro_of_path(path)?;
    let linux = windows_to_wsl(path, Some(&distro))?;
    Some((distro, linux))
}

/// A project location as typed or stored: a Linux path such as `/home/me/chip` becomes the
/// `\\wsl.localhost\<distro>\home\me\chip` form Windows can open; every other string is returned as it came.
/// Only call this on Windows: on Linux and macOS `/home/me/chip` is an ordinary path.
pub fn engine_input_to_host(input: &str, distro: Option<&str>) -> String {
    let t = input.trim();
    if t.starts_with('/') && !t.starts_with("//") {
        if let Some(d) = distro
            && let Some(host) = wsl_to_windows(t, Some(d))
        {
            return host;
        }
    } else if t.starts_with("//") && distro_of_path(t).is_some() {
        return t.replace('/', "\\");
    }
    input.to_string()
}

/// [`engine_input_to_host`] for the machine's own engine (`INDIE_WSL_DISTRO`, else `engine.json`, else the first
/// usable distro). A no-op off Windows and for anything that is not a Linux-style path.
pub fn normalize_project_input(input: &str) -> String {
    if !cfg!(windows) || !input.trim().starts_with('/') {
        return input.to_string();
    }
    let env = std::env::var("INDIE_WSL_DISTRO").ok();
    let engine = crate::native::default_tools_dir().and_then(|d| engine_distro(&d));
    let installed = list_distros();
    let distro = pick_distro(None, env.as_deref(), engine.as_deref(), &installed);
    engine_input_to_host(input, distro.as_deref())
}

/// The home directory of the distro's default user (`printenv HOME`, an argument vector: no shell, ADR-002).
pub fn distro_home(distro: &str) -> Option<String> {
    let mut cmd = Command::new("wsl.exe");
    cmd.env("WSL_UTF8", "1")
        .args(["-d", distro, "-e", "printenv", "HOME"]);
    let out = run_command(
        cmd,
        Some(Duration::from_secs(30)),
        &CancelToken::new(),
        &|_, _| {},
        &keep_stderr,
    )
    .ok()?;
    let home = out
        .stdout
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with('/'))?;
    Some(home.to_string())
}

/// Where "Engine files" starts: the engine user's home as a Windows path (`\\wsl.localhost\<distro>\home\<user>`).
/// `None` off Windows or when no distro can be chosen. The same distro choice as [`normalize_project_input`].
pub fn engine_files_dir() -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let env = std::env::var("INDIE_WSL_DISTRO").ok();
    let engine = crate::native::default_tools_dir().and_then(|d| engine_distro(&d));
    let distro = pick_distro(None, env.as_deref(), engine.as_deref(), &list_distros())?;
    let home = distro_home(&distro)?;
    wsl_to_windows(&home, Some(&distro))
}

/// Installed distros, from `wsl.exe -l -q`.
pub fn list_distros() -> Vec<String> {
    let mut cmd = Command::new("wsl.exe");
    cmd.env("WSL_UTF8", "1").args(["-l", "-q"]);
    let out = run_command(
        cmd,
        Some(Duration::from_secs(15)),
        &CancelToken::new(),
        &|_, _| {},
        &|_| true,
    );
    match out {
        Ok(o) if o.success() => parse_distro_list(o.stdout.as_bytes()),
        _ => Vec::new(),
    }
}

/// Parses `wsl -l -q` output, which is UTF-16LE unless WSL_UTF8=1 is honoured.
pub fn parse_distro_list(bytes: &[u8]) -> Vec<String> {
    let text = if bytes.len() >= 2 && bytes.iter().skip(1).step_by(2).all(|b| *b == 0) {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    text.lines()
        .map(|l| l.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}' || c == '\0'))
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// `F:\Projects\x` → `/mnt/f/Projects/x`; `\\wsl.localhost\<distro>\home\u` → `/home/u`.
pub fn windows_to_wsl(path: &str, distro: Option<&str>) -> Option<String> {
    // Verbatim forms: `\\?\C:\x` is `C:\x`, and `\\?\UNC\host\share` is `\\host\share` (what canonicalize gives a
    // project that lives on a WSL distro's disk).
    let unc;
    let p = if let Some(r) = path.strip_prefix(r"\\?\UNC\") {
        unc = format!(r"\\{r}");
        unc.as_str()
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(path)
    };
    let bytes = p.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let rest = p[2..].replace('\\', "/");
        let rest = rest.trim_start_matches('/');
        return Some(if rest.is_empty() {
            format!("/mnt/{drive}")
        } else {
            format!("/mnt/{drive}/{rest}")
        });
    }
    for prefix in [r"\\wsl.localhost\", r"\\wsl$\"] {
        if let Some(rest) = p.strip_prefix(prefix) {
            let (d, tail) = rest.split_once('\\').unwrap_or((rest, ""));
            if distro.is_some_and(|want| !want.eq_ignore_ascii_case(d)) {
                return None;
            }
            return Some(format!("/{}", tail.replace('\\', "/")));
        }
    }
    None
}

/// Inverse of [`windows_to_wsl`].
pub fn wsl_to_windows(path: &str, distro: Option<&str>) -> Option<String> {
    if !path.starts_with('/') {
        return None;
    }
    if let Some(rest) = path.strip_prefix("/mnt/") {
        let mut parts = rest.splitn(2, '/');
        let drive = parts.next()?;
        if drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic() {
            let tail = parts.next().unwrap_or("").replace('/', "\\");
            return Some(format!("{}:\\{tail}", drive.to_ascii_uppercase()));
        }
    }
    let d = distro?;
    Some(format!(r"\\wsl.localhost\{d}{}", path.replace('/', "\\")))
}

impl Backend for WslBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Wsl
    }

    fn label(&self) -> String {
        match &self.distro {
            Some(d) => format!("wsl:{d}"),
            None => "wsl".into(),
        }
    }

    fn is_available(&self) -> bool {
        cfg!(windows) && self.distro.is_some()
    }

    fn which(&self, tool: &str) -> Option<String> {
        if !self.is_available() || !is_plain_tool_name(tool) {
            return None;
        }
        let mut cmd = self.base_command();
        cmd.args(["-e", "which", tool]);
        let out = run_command(
            cmd,
            Some(Duration::from_secs(30)),
            &CancelToken::new(),
            &|_, _| {},
            &keep_stderr,
        )
        .ok()?;
        if !out.success() {
            return None;
        }
        out.stdout
            .lines()
            .map(str::trim)
            .find(|l| l.starts_with('/'))
            .map(str::to_string)
    }

    fn to_backend_path(&self, host: &Path) -> Result<String, ExecError> {
        let s = host.to_string_lossy();
        windows_to_wsl(&s, self.distro.as_deref()).ok_or_else(|| ExecError::PathTranslation {
            path: host.to_path_buf(),
            backend: self.label(),
        })
    }

    fn to_host_path(&self, backend_path: &str) -> Option<PathBuf> {
        wsl_to_windows(backend_path, self.distro.as_deref()).map(PathBuf::from)
    }

    fn command(&self, program: &str, args: &[String], cwd: &str) -> Command {
        let mut cmd = self.base_command();
        cmd.args(["--cd", cwd, "-e", program]).args(args);
        cmd
    }

    fn keep_stderr_line(&self, line: &str) -> bool {
        keep_stderr(line)
    }
}

fn keep_stderr(line: &str) -> bool {
    // wsl.exe warns about every Windows PATH entry it can't translate.
    !line.starts_with("wsl: Failed to translate")
}

fn is_plain_tool_name(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drive_paths_round_trip() {
        assert_eq!(
            windows_to_wsl(r"F:\Projects\My Chip\rtl\a.v", None).unwrap(),
            "/mnt/f/Projects/My Chip/rtl/a.v"
        );
        assert_eq!(windows_to_wsl(r"\\?\C:\x", None).unwrap(), "/mnt/c/x");
        assert_eq!(windows_to_wsl("C:\\", None).unwrap(), "/mnt/c");
        assert_eq!(
            wsl_to_windows("/mnt/f/Projects/My Chip/rtl/a.v", None).unwrap(),
            r"F:\Projects\My Chip\rtl\a.v"
        );
    }

    #[test]
    fn unc_paths_map_to_distro_root() {
        assert_eq!(
            windows_to_wsl(r"\\wsl.localhost\Ubuntu\home\me\p", Some("Ubuntu")).unwrap(),
            "/home/me/p"
        );
        assert!(windows_to_wsl(r"\\wsl.localhost\Debian\home", Some("Ubuntu")).is_none());
        assert_eq!(
            wsl_to_windows("/home/me/p", Some("Ubuntu")).unwrap(),
            r"\\wsl.localhost\Ubuntu\home\me\p"
        );
        assert!(wsl_to_windows("relative/x.v", Some("Ubuntu")).is_none());
    }

    #[test]
    fn verbatim_unc_paths_from_canonicalize_map_too() {
        // A project on a distro's disk, after std::fs::canonicalize
        assert_eq!(
            windows_to_wsl(
                r"\\?\UNC\wsl.localhost\Ubuntu\home\me\p\src\a.v",
                Some("Ubuntu")
            )
            .unwrap(),
            "/home/me/p/src/a.v"
        );
        assert!(windows_to_wsl(r"\\?\UNC\wsl.localhost\Debian\home", Some("Ubuntu")).is_none());
        // Verbatim drive paths still work, and a non-WSL share is not mistaken for a distro
        assert_eq!(
            windows_to_wsl(r"\\?\F:\Projects\x", None).unwrap(),
            "/mnt/f/Projects/x"
        );
        assert!(windows_to_wsl(r"\\?\UNC\fileserver\share\x", None).is_none());
    }

    #[test]
    fn parses_utf16_and_utf8_distro_lists() {
        let utf16: Vec<u8> = "docker-desktop\r\nUbuntu\r\n"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert_eq!(parse_distro_list(&utf16), vec!["docker-desktop", "Ubuntu"]);
        assert_eq!(parse_distro_list(b"Ubuntu\n\n"), vec!["Ubuntu"]);
    }

    #[test]
    fn rejects_odd_tool_names() {
        assert!(is_plain_tool_name("verilator"));
        assert!(is_plain_tool_name("g++"));
        assert!(!is_plain_tool_name("x; rm -rf /"));
        assert!(!is_plain_tool_name(""));
    }

    /// Cancelling a WSL run must stop the Linux process, not only the Windows-side `wsl.exe`.
    /// Starts one `sleep 7123` in the distro, cancels it after a second, then looks for it.
    /// Writes nothing; the leftover `sleep` (if the fix is missing) is killed at the end.
    #[test]
    #[ignore = "runs wsl.exe: starts and kills one `sleep 7123` in the detected distro"]
    fn cancel_stops_the_linux_process() {
        use crate::{Arg, ResolvedTool};
        use std::sync::Arc;
        let backend = WslBackend::detect();
        assert!(backend.is_available(), "no WSL distro");
        let backend = Arc::new(backend);
        let tool = ResolvedTool {
            name: "sleep".into(),
            program: "sleep".into(),
            backend: backend.clone(),
        };
        let token = CancelToken::new();
        let t2 = token.clone();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            t2.cancel();
        });
        let out = tool
            .run(
                &[Arg::Lit("7123".into())],
                Path::new(env!("CARGO_MANIFEST_DIR")),
                Some(Duration::from_secs(60)),
                &token,
                &|_, _| {},
            )
            .unwrap();
        canceller.join().unwrap();
        assert!(out.cancelled);

        let probe = |program: &str| {
            let cmd = backend.command(program, &["-f".into(), "^sleep 7123$".into()], "/");
            run_command(
                cmd,
                Some(Duration::from_secs(30)),
                &CancelToken::new(),
                &|_, _| {},
                &keep_stderr,
            )
            .unwrap()
        };
        std::thread::sleep(Duration::from_secs(2));
        let alive = probe("pgrep").exit_code == Some(0);
        probe("pkill"); // never leave it behind, whatever the result
        assert!(!alive, "the Linux `sleep 7123` survived the cancel");
    }
    #[test]
    fn the_distro_of_a_project_is_read_from_its_path() {
        for p in [
            r"\\wsl.localhost\indie-engine-1\home\indie\p",
            r"\\?\UNC\wsl.localhost\indie-engine-1\home\indie\p",
            r"\\wsl$\indie-engine-1\home\indie\p",
            "//wsl.localhost/indie-engine-1/home/indie/p",
            r"\\WSL.LOCALHOST\indie-engine-1",
        ] {
            assert_eq!(distro_of_path(p).as_deref(), Some("indie-engine-1"), "{p}");
        }
        for p in [
            r"F:\Projects\p",
            r"\\server\share\p",
            r"\\wsl.localhost",
            "/home/indie/p",
            "",
        ] {
            assert_eq!(distro_of_path(p), None, "{p}");
        }
        assert_eq!(
            engine_location(r"\\?\UNC\wsl.localhost\e1\home\indie\p"),
            Some(("e1".into(), "/home/indie/p".into()))
        );
        assert_eq!(engine_location(r"F:\p"), None);
    }

    #[test]
    fn the_engine_beats_a_plain_ubuntu_and_the_project_beats_everything() {
        let installed = [
            "Ubuntu".to_string(),
            "docker-desktop".into(),
            "indie-engine-9".into(),
        ];
        // The first installed distro is Ubuntu; the recorded engine must still win.
        assert_eq!(
            pick_distro(None, None, Some("indie-engine-9"), &installed).as_deref(),
            Some("indie-engine-9")
        );
        // A stale record (engine no longer installed) falls back to the first usable distro.
        assert_eq!(
            pick_distro(None, None, Some("indie-engine-1"), &installed).as_deref(),
            Some("Ubuntu")
        );
        assert_eq!(
            pick_distro(None, None, None, &["docker-desktop".to_string()]),
            None
        );
        // The user's explicit choice beats the engine record.
        assert_eq!(
            pick_distro(None, Some(" Ubuntu "), Some("indie-engine-9"), &installed).as_deref(),
            Some("Ubuntu")
        );
        // The distro holding the project's files beats both: no other distro can see those files.
        assert_eq!(
            pick_distro(Some("indie-engine-9"), Some("Ubuntu"), None, &installed).as_deref(),
            Some("indie-engine-9")
        );
    }

    #[test]
    fn the_engine_record_is_read_from_engine_json() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(engine_distro(dir.path()), None);
        let write = |t: &str| std::fs::write(dir.path().join("engine.json"), t).unwrap();
        write(
            r#"{"current":{"kind":"wsl","name":"indie-engine-2026.12.07-3","version":"x","dir":null},"previous":null}"#,
        );
        assert_eq!(
            engine_distro(dir.path()).as_deref(),
            Some("indie-engine-2026.12.07-3")
        );
        write(
            r#"{"current":{"kind":"docker","name":"img","version":"x","dir":null},"previous":null}"#,
        );
        assert_eq!(engine_distro(dir.path()), None);
        write(r#"{"current":null,"previous":null}"#);
        assert_eq!(engine_distro(dir.path()), None);
        write("not json");
        assert_eq!(engine_distro(dir.path()), None);
    }

    #[test]
    fn a_typed_linux_path_becomes_the_engine_unc_path() {
        let d = Some("indie-engine-1");
        assert_eq!(
            engine_input_to_host("/home/indie/reflex-s1", d),
            r"\\wsl.localhost\indie-engine-1\home\indie\reflex-s1"
        );
        assert_eq!(
            engine_input_to_host("  /home/indie/p/ ", d),
            r"\\wsl.localhost\indie-engine-1\home\indie\p\"
        );
        assert_eq!(
            engine_input_to_host("//wsl.localhost/e/home/x", d),
            r"\\wsl.localhost\e\home\x"
        );
        // Windows paths, UNC paths, relative paths and an unknown distro are left alone.
        for p in [
            r"F:\Projects\p",
            r"\\wsl.localhost\e\home\x",
            "rel/dir",
            "//server/share",
        ] {
            assert_eq!(engine_input_to_host(p, d), p);
        }
        assert_eq!(engine_input_to_host("/home/x", None), "/home/x");
        // Round trip through the translation the backend uses.
        let host = engine_input_to_host("/home/indie/reflex-s1", d);
        assert_eq!(
            windows_to_wsl(&host, d).as_deref(),
            Some("/home/indie/reflex-s1")
        );
    }
}
