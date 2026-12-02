//! Runs tools directly on the host OS.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{Backend, BackendKind, ExecError};

/// Alternative executable names for a tool. The first one found wins.
fn aliases(tool: &str) -> Vec<String> {
    let mut names = vec![tool.to_string()];
    match tool {
        // OSS CAD Suite on Windows ships the real binary as verilator_bin.exe
        // (verilator itself is a Perl wrapper there).
        "verilator" if cfg!(windows) => names.push("verilator_bin".into()),
        // YoWASP (pip install yowasp-yosys) runs Yosys as WebAssembly on any OS.
        "yosys" => names.push("yowasp-yosys".into()),
        "sby" => names.push("yowasp-sby".into()),
        _ => {}
    }
    names
}

#[derive(Debug, Clone)]
pub struct NativeBackend {
    search_dirs: Vec<PathBuf>,
}

impl NativeBackend {
    /// Search order: `INDIE_TOOL_PATH`, an OSS CAD Suite install (`INDIE_OSS_CAD_SUITE`
    /// or the default location), `PATH`, then well-known install dirs.
    pub fn from_env() -> Self {
        let mut dirs = Vec::new();
        if let Some(p) = std::env::var_os("INDIE_TOOL_PATH") {
            dirs.extend(std::env::split_paths(&p));
        }
        if let Some(p) = std::env::var_os("INDIE_OSS_CAD_SUITE") {
            dirs.push(PathBuf::from(p).join("bin"));
        }
        if let Some(local) = default_tools_dir() {
            if let Some(active) = managed_bundle_dir(&local, "oss-cad-suite") {
                dirs.push(active.join("bin"));
            }
            // A hand-made install in the default location also works.
            dirs.push(local.join("oss-cad-suite").join("bin"));
        }
        if let Some(p) = std::env::var_os("PATH") {
            dirs.extend(std::env::split_paths(&p));
        }
        if cfg!(windows) {
            dirs.push(PathBuf::from(r"C:\oss-cad-suite\bin"));
            dirs.push(PathBuf::from(r"C:\iverilog\bin"));
        } else {
            dirs.push(PathBuf::from("/opt/oss-cad-suite/bin"));
        }
        Self::with_search_dirs(dirs)
    }

    pub fn with_search_dirs(search_dirs: Vec<PathBuf>) -> Self {
        Self { search_dirs }
    }

    fn find(&self, name: &str) -> Option<PathBuf> {
        let exts: &[&str] = if cfg!(windows) {
            &[".exe", ".cmd", ".bat"]
        } else {
            &[""]
        };
        for dir in &self.search_dirs {
            for ext in exts {
                let candidate = dir.join(format!("{name}{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        None
    }
}

/// Where `indie setup` installs managed tools. `INDIE_TOOLS_DIR` overrides the default
/// (`%LOCALAPPDATA%\indie` on Windows, `~/.local/share/indie` elsewhere).
pub fn default_tools_dir() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("INDIE_TOOLS_DIR").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("indie"))
    } else {
        std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share/indie"))
    }
}

/// The pointer file `indie setup` keeps for a bundle: `<tools>/<bundle>.current` (and
/// `.previous` for rollback). It holds one line, the name of the install directory
/// (`oss-cad-suite-2026-11-26`) inside the tools directory. A plain file is replaced
/// atomically on every OS and needs no privileges, unlike symlinks and junctions.
pub fn bundle_pointer_path(tools_dir: &Path, bundle: &str, slot: &str) -> PathBuf {
    tools_dir.join(format!("{bundle}.{slot}"))
}

/// The directory of the active managed install of `bundle`, if there is one.
pub fn managed_bundle_dir(tools_dir: &Path, bundle: &str) -> Option<PathBuf> {
    let text = std::fs::read_to_string(bundle_pointer_path(tools_dir, bundle, "current")).ok()?;
    let name = text.lines().next()?.trim();
    let plain = !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', ':']);
    let dir = tools_dir.join(name);
    (plain && dir.is_dir()).then_some(dir)
}

/// Environment OSS CAD Suite tools need, mirroring its `environment.bat` / `environment`
/// activation script. `root` is the suite directory (the parent of `bin`).
pub fn oss_cad_suite_env(root: &Path) -> Vec<(&'static str, std::ffi::OsString)> {
    use std::ffi::OsString;
    let mut env: Vec<(&'static str, OsString)> = Vec::new();
    let mut path = vec![root.join("bin")];
    if root.join("lib").is_dir() {
        // On Windows the DLLs the tools load live in lib\.
        path.push(root.join("lib"));
    }
    if root.join("py3bin").is_dir() {
        path.push(root.join("py3bin"));
    }
    if let Some(p) = std::env::var_os("PATH") {
        path.extend(std::env::split_paths(&p));
    }
    if let Ok(joined) = std::env::join_paths(path) {
        env.push(("PATH", joined));
    }
    // environment.bat sets YOSYSHQ_ROOT with a trailing separator.
    let mut root_s = root.as_os_str().to_os_string();
    root_s.push(std::path::MAIN_SEPARATOR_STR);
    env.push(("YOSYSHQ_ROOT", root_s));
    let cacert = root.join("etc").join("cacert.pem");
    if cacert.is_file() {
        env.push(("SSL_CERT_FILE", cacert.into_os_string()));
    }
    for exe in ["python3.exe", "python3"] {
        let py = root.join("lib").join(exe);
        if py.is_file() {
            env.push(("PYTHON_EXECUTABLE", py.into_os_string()));
            break;
        }
    }
    env.push((
        "QT_PLUGIN_PATH",
        root.join("lib")
            .join("qt6")
            .join("plugins")
            .into_os_string(),
    ));
    env.push(("QT_LOGGING_RULES", "*=false".into()));
    env.push(("GTK_EXE_PREFIX", root.as_os_str().to_os_string()));
    env.push(("GTK_DATA_PREFIX", root.as_os_str().to_os_string()));
    let loaders = root.join("lib/gdk-pixbuf-2.0/2.10.0");
    if loaders.is_dir() {
        env.push((
            "GDK_PIXBUF_MODULEDIR",
            loaders.join("loaders").into_os_string(),
        ));
        env.push((
            "GDK_PIXBUF_MODULE_FILE",
            loaders.join("loaders.cache").into_os_string(),
        ));
    }
    // On Windows the suite ships `verilator` as a Perl wrapper and we run `verilator_bin`
    // directly; the wrapper is what normally points it at its install, so do that here.
    let verilator_root = root.join("share").join("verilator");
    if verilator_root.is_dir() {
        env.push(("VERILATOR_ROOT", verilator_root.into_os_string()));
    }
    let share = root.join("share").join("openFPGALoader");
    if share.is_dir() {
        env.push(("OPENFPGALOADER_SOJ_DIR", share.into_os_string()));
    }
    env
}

/// The suite root when `program` is `<root>/bin/<tool>` of an OSS CAD Suite install
/// (recognised by its activation script).
fn oss_cad_suite_root_of(program: &Path) -> Option<PathBuf> {
    let bin = program.parent()?;
    if bin.file_name()? != "bin" {
        return None;
    }
    let root = bin.parent()?;
    let marker = if cfg!(windows) {
        "environment.bat"
    } else {
        "environment"
    };
    root.join(marker).is_file().then(|| root.to_path_buf())
}

impl Backend for NativeBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Native
    }

    fn label(&self) -> String {
        "native".into()
    }

    fn is_available(&self) -> bool {
        true
    }

    fn which(&self, tool: &str) -> Option<String> {
        aliases(tool)
            .iter()
            .find_map(|n| self.find(n))
            .map(|p| p.to_string_lossy().into_owned())
    }

    fn to_backend_path(&self, host: &Path) -> Result<String, ExecError> {
        Ok(host.to_string_lossy().into_owned())
    }

    fn to_host_path(&self, backend_path: &str) -> Option<PathBuf> {
        Some(PathBuf::from(backend_path))
    }

    fn command(&self, program: &str, args: &[String], cwd: &str) -> Command {
        let mut cmd = Command::new(program);
        cmd.args(args).current_dir(cwd);
        // OSS CAD Suite tools need the environment its activation script sets up.
        // Apply it to this process only, never to ours.
        if let Some(root) = oss_cad_suite_root_of(Path::new(program)) {
            for (k, v) in oss_cad_suite_env(&root) {
                cmd.env(k, v);
            }
        } else if cfg!(windows)
            && let Some(dir) = Path::new(program).parent()
        {
            let mut paths = vec![dir.to_path_buf()];
            if let Some(lib) = dir.parent().map(|p| p.join("lib"))
                && dir
                    .file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case("bin"))
                && lib.is_dir()
            {
                paths.push(lib);
            }
            if let Some(p) = std::env::var_os("PATH") {
                paths.extend(std::env::split_paths(&p));
            }
            if let Ok(joined) = std::env::join_paths(paths) {
                cmd.env("PATH", joined);
            }
        }
        cmd
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_tool_and_alias_in_search_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let ext = if cfg!(windows) { ".exe" } else { "" };
        std::fs::write(tmp.path().join(format!("iverilog{ext}")), "").unwrap();
        std::fs::write(tmp.path().join(format!("yowasp-yosys{ext}")), "").unwrap();
        let b = NativeBackend::with_search_dirs(vec![tmp.path().to_path_buf()]);
        assert!(b.which("iverilog").unwrap().contains("iverilog"));
        assert!(b.which("yosys").unwrap().contains("yowasp-yosys"));
        assert!(b.which("openroad").is_none());
    }

    #[test]
    fn managed_bundle_dir_follows_the_pointer_file() {
        let tmp = tempfile::tempdir().unwrap();
        let tools = tmp.path();
        assert!(managed_bundle_dir(tools, "oss-cad-suite").is_none());
        std::fs::create_dir(tools.join("oss-cad-suite-1")).unwrap();
        let ptr = bundle_pointer_path(tools, "oss-cad-suite", "current");
        std::fs::write(
            &ptr,
            "oss-cad-suite-1
",
        )
        .unwrap();
        assert_eq!(
            managed_bundle_dir(tools, "oss-cad-suite").unwrap(),
            tools.join("oss-cad-suite-1")
        );
        // Names that could point elsewhere are ignored.
        for bad in ["../x", "..", "a/b", r"a\b", "C:x", ""] {
            std::fs::write(&ptr, bad).unwrap();
            assert!(
                managed_bundle_dir(tools, "oss-cad-suite").is_none(),
                "{bad}"
            );
        }
        // A pointer to a deleted directory is ignored.
        std::fs::write(&ptr, "oss-cad-suite-9").unwrap();
        assert!(managed_bundle_dir(tools, "oss-cad-suite").is_none());
    }

    #[test]
    fn suite_env_puts_bin_and_lib_on_path_and_sets_the_root() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::create_dir_all(root.join("lib")).unwrap();
        let env = oss_cad_suite_env(root);
        let get = |k: &str| env.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone());
        let path = get("PATH").unwrap();
        let dirs: Vec<_> = std::env::split_paths(&path).collect();
        assert_eq!(dirs[0], root.join("bin"));
        assert_eq!(dirs[1], root.join("lib"));
        let r = get("YOSYSHQ_ROOT").unwrap();
        assert!(r.to_string_lossy().ends_with(std::path::MAIN_SEPARATOR));
        assert!(
            get("SSL_CERT_FILE").is_none(),
            "only set when the file exists"
        );
    }
}
