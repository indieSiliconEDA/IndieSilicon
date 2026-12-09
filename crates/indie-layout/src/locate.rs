//! Finding KLayout. The GUI should be native, so: `INDIE_KLAYOUT`, then PATH, then the usual
//! install folders. The Windows registry and WSLg are fallbacks and produce a warning.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use indie_exec::process::run_command;
use indie_exec::wsl::{WslBackend, windows_to_wsl};

use crate::CancelToken;
use crate::LayoutError;

/// Where an installation was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// `INDIE_KLAYOUT`.
    Env,
    /// PATH or a standard install folder.
    Native,
    /// A Windows uninstall registry entry (fallback).
    Registry,
    /// Inside a WSL distro, shown through WSLg (fallback).
    Wsl,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Origin::Env => "env",
            Origin::Native => "native",
            Origin::Registry => "registry",
            Origin::Wsl => "wsl",
        }
    }
}

/// A KLayout installation.
#[derive(Debug, Clone)]
pub struct KLayout {
    /// The GUI executable. For [`Origin::Wsl`] this is a Linux path inside `distro`.
    pub program: PathBuf,
    pub origin: Origin,
    pub distro: Option<String>,
    /// Things the user should know (for example that WSLg is in use).
    pub warnings: Vec<String>,
}

/// Where to look. Built from the process environment by [`Locations::from_env`]; tests build
/// their own.
#[derive(Debug, Clone, Default)]
pub struct Locations {
    pub override_path: Option<PathBuf>,
    pub path_dirs: Vec<PathBuf>,
    pub install_dirs: Vec<PathBuf>,
    pub names: Vec<&'static str>,
}

const WINDOWS_NAMES: &[&str] = &["klayout_app.exe", "klayout.exe"];
const UNIX_NAMES: &[&str] = &["klayout", "klayout_app"];

impl Locations {
    pub fn from_env() -> Self {
        let env = |k: &str| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let names = if cfg!(windows) {
            WINDOWS_NAMES
        } else {
            UNIX_NAMES
        };
        let path_dirs = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        let mut install = Vec::new();
        if cfg!(windows) {
            if let Some(a) = env("APPDATA") {
                install.push(a.join("KLayout"));
            }
            if let Some(l) = env("LOCALAPPDATA") {
                install.push(l.join("Programs").join("KLayout"));
                install.push(l.join("KLayout"));
            }
            for var in ["ProgramFiles", "ProgramFiles(x86)"] {
                let root = env(var).unwrap_or_else(|| {
                    PathBuf::from(if var == "ProgramFiles" {
                        r"C:\Program Files"
                    } else {
                        r"C:\Program Files (x86)"
                    })
                });
                install.extend(klayout_dirs_in(&root));
            }
        } else if cfg!(target_os = "macos") {
            let apps = [
                "/Applications/klayout.app",
                "/Applications/KLayout/klayout.app",
                "/Applications/KLayout.app",
            ];
            for a in apps {
                install.push(PathBuf::from(a).join("Contents/MacOS"));
            }
            if let Some(h) = env("HOME") {
                install.push(h.join("Applications/klayout.app/Contents/MacOS"));
            }
            install.push("/opt/homebrew/bin".into());
            install.push("/usr/local/bin".into());
        } else {
            for d in [
                "/usr/bin",
                "/usr/local/bin",
                "/opt/klayout/bin",
                "/opt/klayout",
                "/snap/bin",
            ] {
                install.push(PathBuf::from(d));
            }
            if let Some(h) = env("HOME") {
                install.push(h.join(".local/bin"));
            }
        }
        Self {
            override_path: env("INDIE_KLAYOUT"),
            path_dirs,
            install_dirs: install,
            names: names.to_vec(),
        }
    }
}

/// `<root>\KLayout*` folders, newest name first (so `KLayout-0.30` beats `KLayout-0.28`).
fn klayout_dirs_in(root: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut v: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .to_ascii_lowercase()
                .starts_with("klayout")
        })
        .map(|e| e.path())
        .collect();
    v.sort();
    v.reverse();
    v
}

fn exe_in(dir: &Path, names: &[&str]) -> Option<PathBuf> {
    names.iter().map(|n| dir.join(n)).find(|p| p.is_file())
}

impl KLayout {
    /// Native first (override, PATH, install folders), then the registry and WSLg with a warning.
    pub fn locate() -> Result<KLayout, LayoutError> {
        let loc = Locations::from_env();
        match Self::locate_in(&loc) {
            Ok(k) => Ok(k),
            Err(LayoutError::NotFound { tried }) => {
                if let Some(k) = locate_via_registry(&loc.names) {
                    return Ok(k);
                }
                if let Some(k) = locate_in_wsl() {
                    return Ok(k);
                }
                Err(LayoutError::NotFound { tried })
            }
            Err(e) => Err(e),
        }
    }

    /// The native search only (no registry, no WSL). Pure enough to test with temp folders.
    pub fn locate_in(loc: &Locations) -> Result<KLayout, LayoutError> {
        let native = |program: PathBuf, origin| KLayout {
            program,
            origin,
            distro: None,
            warnings: Vec::new(),
        };
        if let Some(o) = &loc.override_path {
            if o.is_file() {
                return Ok(native(o.clone(), Origin::Env));
            }
            if let Some(p) = exe_in(o, &loc.names) {
                return Ok(native(p, Origin::Env));
            }
            return Err(LayoutError::BadOverride(o.clone()));
        }
        for d in loc.path_dirs.iter().chain(&loc.install_dirs) {
            if let Some(p) = exe_in(d, &loc.names) {
                return Ok(native(p, Origin::Native));
            }
        }
        let mut tried = vec![format!("PATH ({})", loc.names.join(" or "))];
        tried.extend(loc.install_dirs.iter().map(|d| d.display().to_string()));
        Err(LayoutError::NotFound {
            tried: tried.join(", "),
        })
    }

    /// Converts a host path into the form KLayout sees: unchanged natively, `/mnt/c/...` in WSL.
    /// Existing paths are canonicalized; others are made absolute.
    pub fn host_path(&self, p: &Path) -> Result<String, LayoutError> {
        let abs = match dunce::canonicalize(p) {
            Ok(a) => a,
            Err(_) => std::path::absolute(p)
                .map_err(|e| LayoutError::io(format!("resolving {}", p.display()), e))?,
        };
        let s = abs.to_string_lossy().into_owned();
        if self.origin == Origin::Wsl {
            windows_to_wsl(&s, self.distro.as_deref())
                .ok_or_else(|| LayoutError::PathTranslation(p.to_path_buf()))
        } else if cfg!(windows) {
            // KLayout treats backslashes in command-line file names as escapes (a folder
            // named `fixtures` after `\f` breaks), and a bad name opens a modal error dialog.
            // Forward slashes are valid on Windows.
            Ok(s.replace(std::path::MAIN_SEPARATOR, "/"))
        } else {
            Ok(s)
        }
    }

    /// Builds the process command: an argument vector, never a shell string. For WSL the
    /// environment travels through `WSLENV`.
    pub fn command(&self, args: &[String], env: &[(&str, String)]) -> Command {
        let mut cmd = if self.origin == Origin::Wsl {
            let mut c = Command::new("wsl.exe");
            c.env("WSL_UTF8", "1");
            if let Some(d) = &self.distro {
                c.args(["-d", d]);
            }
            c.arg("-e").arg(&self.program);
            c
        } else {
            Command::new(&self.program)
        };
        cmd.args(args);
        for (k, v) in env {
            cmd.env(k, v);
        }
        if self.origin == Origin::Wsl && !env.is_empty() {
            let mut list: OsString = std::env::var_os("WSLENV").unwrap_or_default();
            for (k, _) in env {
                if !list.is_empty() {
                    list.push(":");
                }
                list.push(k);
            }
            cmd.env("WSLENV", list);
        }
        cmd
    }

    /// `KLayout 0.30.7` -> `0.30.7`, from `klayout -v`.
    pub fn version(&self) -> Option<String> {
        let out = run_command(
            self.command(&["-v".into()], &[]),
            Some(Duration::from_secs(20)),
            &CancelToken::new(),
            &|_, _| {},
            &|_| true,
        )
        .ok()?;
        parse_version(&out.stdout)
    }
}

pub(crate) fn parse_version(text: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.trim().strip_prefix("KLayout "))
        .map(|v| v.trim().to_string())
}

fn locate_via_registry(names: &[&'static str]) -> Option<KLayout> {
    if !cfg!(windows) {
        return None;
    }
    for hive in ["HKCU", "HKLM"] {
        let key = format!(r"{hive}\Software\Microsoft\Windows\CurrentVersion\Uninstall\KLayout");
        let mut cmd = Command::new("reg");
        cmd.args(["query", &key, "/v", "UninstallString"]);
        let out = run_command(
            cmd,
            Some(Duration::from_secs(10)),
            &CancelToken::new(),
            &|_, _| {},
            &|_| true,
        )
        .ok()?;
        if let Some(dir) = parse_reg_uninstall_dir(&out.stdout)
            && let Some(p) = exe_in(&dir, names)
        {
            return Some(KLayout {
                program: p,
                origin: Origin::Registry,
                distro: None,
                warnings: vec![format!(
                    "KLayout was found through the Windows registry ({}), not in a standard folder or PATH",
                    dir.display()
                )],
            });
        }
    }
    None
}

/// Folder of the uninstaller named by `reg query ... /v UninstallString`.
pub(crate) fn parse_reg_uninstall_dir(text: &str) -> Option<PathBuf> {
    let line = text.lines().find(|l| l.contains("UninstallString"))?;
    let (_, value) = line.split_once("REG_SZ")?;
    let value = value.trim().trim_matches('"');
    Path::new(value).parent().map(Path::to_path_buf)
}

fn locate_in_wsl() -> Option<KLayout> {
    if !cfg!(windows) {
        return None;
    }
    let distro = WslBackend::detect().distro()?.to_string();
    let mut cmd = Command::new("wsl.exe");
    cmd.env("WSL_UTF8", "1")
        .args(["-d", &distro, "-e", "which", "klayout"]);
    let out = run_command(
        cmd,
        Some(Duration::from_secs(20)),
        &CancelToken::new(),
        &|_, _| {},
        &|_| true,
    )
    .ok()?;
    let path = out.stdout.lines().next()?.trim().to_string();
    if !out.success() || !path.starts_with('/') {
        return None;
    }
    Some(KLayout {
        warnings: vec![format!(
            "no native KLayout found: using {path} in WSL distro '{distro}' through WSLg. \
             A native install (klayout.de) is faster and better integrated"
        )],
        program: PathBuf::from(path),
        origin: Origin::Wsl,
        distro: Some(distro),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"").unwrap();
    }

    fn loc(root: &Path) -> Locations {
        Locations {
            override_path: None,
            path_dirs: vec![root.join("onpath")],
            install_dirs: vec![root.join("KLayout")],
            names: vec!["klayout_app.exe", "klayout.exe"],
        }
    }

    #[test]
    fn finds_in_install_folder() {
        let d = tempfile::tempdir().unwrap();
        touch(&d.path().join("KLayout/klayout_app.exe"));
        let k = KLayout::locate_in(&loc(d.path())).unwrap();
        assert_eq!(k.origin, Origin::Native);
        assert!(k.program.ends_with("klayout_app.exe"));
        assert!(k.warnings.is_empty());
    }

    #[test]
    fn path_beats_install_folder() {
        let d = tempfile::tempdir().unwrap();
        touch(&d.path().join("KLayout/klayout_app.exe"));
        touch(&d.path().join("onpath/klayout.exe"));
        let k = KLayout::locate_in(&loc(d.path())).unwrap();
        assert!(k.program.starts_with(d.path().join("onpath")));
    }

    #[test]
    fn override_wins_and_accepts_a_folder() {
        let d = tempfile::tempdir().unwrap();
        touch(&d.path().join("KLayout/klayout_app.exe"));
        touch(&d.path().join("mine/klayout.exe"));
        let mut l = loc(d.path());
        l.override_path = Some(d.path().join("mine"));
        let k = KLayout::locate_in(&l).unwrap();
        assert_eq!(k.origin, Origin::Env);
        assert!(k.program.starts_with(d.path().join("mine")));
        l.override_path = Some(d.path().join("mine/klayout.exe"));
        assert_eq!(KLayout::locate_in(&l).unwrap().origin, Origin::Env);
    }

    #[test]
    fn bad_override_is_an_error_not_a_fallthrough() {
        let d = tempfile::tempdir().unwrap();
        touch(&d.path().join("KLayout/klayout_app.exe"));
        let mut l = loc(d.path());
        l.override_path = Some(d.path().join("nope"));
        assert!(matches!(
            KLayout::locate_in(&l),
            Err(LayoutError::BadOverride(_))
        ));
    }

    #[test]
    fn not_found_lists_where_it_looked() {
        let d = tempfile::tempdir().unwrap();
        let e = KLayout::locate_in(&loc(d.path())).unwrap_err();
        let msg = e.to_string();
        assert!(matches!(e, LayoutError::NotFound { .. }));
        assert!(
            msg.contains("INDIE_KLAYOUT") && msg.contains("klayout_app.exe"),
            "{msg}"
        );
    }

    #[test]
    fn parses_reg_output_and_version() {
        assert_eq!(parse_reg_uninstall_dir("nothing"), None);
        assert_eq!(parse_version("KLayout 0.30.7\n").as_deref(), Some("0.30.7"));
        assert_eq!(parse_version("garbage"), None);
        // `reg query` runs on Windows only, and only there do paths split on '\'
        if cfg!(windows) {
            let reg = "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\KLayout\r\n    UninstallString    REG_SZ    C:\\Users\\a b\\AppData\\Roaming\\KLayout\\klayout-uninstall.exe\r\n";
            assert_eq!(
                parse_reg_uninstall_dir(reg).unwrap(),
                Path::new("C:\\Users\\a b\\AppData\\Roaming\\KLayout")
            );
        }
    }

    #[test]
    fn wsl_command_is_an_argument_vector_with_wslenv() {
        let k = KLayout {
            program: "/usr/bin/klayout".into(),
            origin: Origin::Wsl,
            distro: Some("Ubuntu".into()),
            warnings: vec![],
        };
        let c = k.command(
            &["-zz".into(), "a b".into()],
            &[("INDIE_BRIDGE_TOKEN", "t".into())],
        );
        let args: Vec<_> = c
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(c.get_program().to_string_lossy(), "wsl.exe");
        assert_eq!(
            args,
            ["-d", "Ubuntu", "-e", "/usr/bin/klayout", "-zz", "a b"]
        );
        let wslenv = c
            .get_envs()
            .find(|(k, _)| *k == "WSLENV")
            .and_then(|(_, v)| v)
            .unwrap();
        assert!(wslenv.to_string_lossy().contains("INDIE_BRIDGE_TOKEN"));
    }

    #[test]
    fn host_path_translates_for_wsl_only() {
        let wsl = KLayout {
            program: "/usr/bin/klayout".into(),
            origin: Origin::Wsl,
            distro: Some("Ubuntu".into()),
            warnings: vec![],
        };
        if cfg!(windows) {
            assert_eq!(
                wsl.host_path(Path::new(r"C:\no\such\file.gds")).unwrap(),
                "/mnt/c/no/such/file.gds"
            );
        }
        let native = KLayout {
            origin: Origin::Native,
            distro: None,
            ..wsl
        };
        assert!(
            native
                .host_path(Path::new("x.gds"))
                .unwrap()
                .ends_with("x.gds")
        );
    }
}
