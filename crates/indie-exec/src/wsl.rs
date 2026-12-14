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
    /// Picks the distro from `INDIE_WSL_DISTRO`, else the first usable installed distro.
    pub fn detect() -> Self {
        if !cfg!(windows) {
            return Self { distro: None };
        }
        if let Ok(d) = std::env::var("INDIE_WSL_DISTRO")
            && !d.trim().is_empty()
        {
            return Self {
                distro: Some(d.trim().to_string()),
            };
        }
        let distro = list_distros()
            .into_iter()
            .find(|d| !IGNORED_DISTROS.contains(&d.as_str()));
        Self { distro }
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
}
