//! Host programs the OSS CAD Suite needs but does not ship.
//!
//! EQY schedules its proofs with `make` and runs every strategy through `bash` (using
//! `grep` and `awk`). The Windows build of the suite contains none of them, so on native
//! Windows they must come from the host (Git for Windows, MSYS2, ...). Linux and macOS
//! have them already, and the Docker and WSL backends bring their own.
//! `indie setup` does not bundle them: they are a licensing and maintenance burden of
//! their own, and a pinned MSYS2 set would be larger than the suite's EQY use justifies.
//! It checks and prints exact instructions instead.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde::Serialize;

pub const EQY_PROGRAMS: [&str; 4] = ["make", "bash", "grep", "awk"];

#[derive(Debug, Clone, Serialize)]
pub struct ProgramStatus {
    pub name: &'static str,
    /// Where it was found on PATH.
    pub path: Option<PathBuf>,
    /// Found, but probably not usable (see `note`).
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Prerequisites {
    /// The tool these are for.
    pub tool: &'static str,
    /// False when the host needs nothing extra (not native Windows).
    pub required: bool,
    pub programs: Vec<ProgramStatus>,
    /// How to fix what is missing; empty when nothing is.
    pub advice: String,
}

impl Prerequisites {
    pub fn missing(&self) -> Vec<&'static str> {
        self.programs
            .iter()
            .filter(|p| p.path.is_none())
            .map(|p| p.name)
            .collect()
    }

    pub fn ok(&self) -> bool {
        !self.required
            || (self.missing().is_empty() && self.programs.iter().all(|p| p.note.is_none()))
    }
}

/// Checks `make`, `bash`, `grep` and `awk` on this process's PATH (native Windows only).
pub fn eqy_prerequisites() -> Prerequisites {
    let path = std::env::var_os("PATH").unwrap_or_default();
    eqy_prerequisites_in(&path, cfg!(windows))
}

pub fn eqy_prerequisites_in(path: &OsStr, windows: bool) -> Prerequisites {
    if !windows {
        return Prerequisites {
            tool: "eqy",
            required: false,
            programs: Vec::new(),
            advice: String::new(),
        };
    }
    let dirs: Vec<PathBuf> = std::env::split_paths(path).collect();
    let programs: Vec<ProgramStatus> = EQY_PROGRAMS
        .iter()
        .map(|name| {
            let found = dirs.iter().find_map(|d| find_in(d, name));
            let note = found.as_deref().and_then(|p| suspicious(name, p));
            ProgramStatus {
                name,
                path: found,
                note,
            }
        })
        .collect();
    let mut p = Prerequisites {
        tool: "eqy",
        required: true,
        programs,
        advice: String::new(),
    };
    if !p.ok() {
        let mut need = p.missing();
        if p.programs.iter().any(|x| x.note.is_some()) {
            need.push("bash");
        }
        p.advice = advice(&need);
    }
    p
}

fn find_in(dir: &Path, name: &str) -> Option<PathBuf> {
    ["exe", "bat", "cmd"]
        .iter()
        .map(|ext| dir.join(format!("{name}.{ext}")))
        .find(|p| p.is_file())
}

/// `bash.exe` in System32 or WindowsApps is the WSL launcher: it runs the script inside
/// Linux with Windows paths, which breaks EQY. It needs an MSYS2/Git bash first on PATH.
fn suspicious(name: &str, path: &Path) -> Option<String> {
    if name != "bash" {
        return None;
    }
    let lower = path
        .to_string_lossy()
        .to_ascii_lowercase()
        .replace('/', "\\");
    (lower.contains("\\windows\\system32\\") || lower.contains("\\windowsapps\\")).then(|| {
        "this is the WSL launcher, not an MSYS2/Git bash; put Git for Windows' usr\\bin \
         before it on PATH"
            .to_string()
    })
}

fn advice(missing: &[&str]) -> String {
    let mut s = String::new();
    if missing.iter().any(|m| ["bash", "grep", "awk"].contains(m)) {
        s.push_str(
            "bash, grep and awk: install Git for Windows (`winget install Git.Git`) and add \
             `C:\\Program Files\\Git\\usr\\bin` to PATH (or install MSYS2 and add its \
             `usr\\bin`).\n",
        );
    }
    if missing.contains(&"make") {
        s.push_str(
            "make: `winget install ezwinports.make`, or MSYS2's `pacman -S make`. The program \
             must be named `make` (MinGW's `mingw32-make` needs a `make.bat` wrapper).\n",
        );
    }
    s.push_str("Or run EQY through the Docker or WSL backend, which already have them.");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(dir: &Path, name: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), "").unwrap();
    }

    fn path_of(dirs: &[&Path]) -> std::ffi::OsString {
        std::env::join_paths(dirs).unwrap()
    }

    #[test]
    fn not_required_off_windows() {
        let p = eqy_prerequisites_in(OsStr::new(""), false);
        assert!(!p.required && p.ok() && p.advice.is_empty());
    }

    #[test]
    fn reports_each_missing_program_with_advice() {
        let tmp = tempfile::tempdir().unwrap();
        let git = tmp.path().join("Git").join("usr").join("bin");
        for n in ["bash.exe", "grep.exe", "awk.exe"] {
            touch(&git, n);
        }
        let p = eqy_prerequisites_in(&path_of(&[&git]), true);
        assert!(p.required && !p.ok());
        assert_eq!(p.missing(), vec!["make"]);
        assert!(p.advice.contains("ezwinports.make"));
        assert!(!p.advice.contains("Git.Git"), "bash/grep/awk are present");

        let tools = tmp.path().join("tools");
        touch(&tools, "make.bat");
        let p = eqy_prerequisites_in(&path_of(&[&git, &tools]), true);
        assert!(p.ok(), "{p:?}");
        assert!(p.advice.is_empty());
    }

    #[test]
    fn everything_missing_names_all_four() {
        let tmp = tempfile::tempdir().unwrap();
        let p = eqy_prerequisites_in(&path_of(&[tmp.path()]), true);
        assert_eq!(p.missing(), vec!["make", "bash", "grep", "awk"]);
        assert!(p.advice.contains("Git.Git") && p.advice.contains("ezwinports.make"));
    }

    #[test]
    fn the_wsl_launcher_does_not_count_as_a_usable_bash() {
        let tmp = tempfile::tempdir().unwrap();
        let sys = tmp.path().join("Windows").join("System32");
        touch(&sys, "bash.exe");
        let p = eqy_prerequisites_in(&path_of(&[&sys]), true);
        let bash = p.programs.iter().find(|p| p.name == "bash").unwrap();
        assert!(bash.path.is_some() && bash.note.is_some());
        assert!(!p.ok());
    }
}
