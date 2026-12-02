//! Where a flow runs inside the Linux backend (ADR-008, ADR-013).
//!
//! OpenROAD and PDK installers are slow or refuse to run on `/mnt/c`. A [`LinuxWorkdir`]
//! decides where the project lives for the duration of a run and brings results back.
//! [`PassThrough`] uses the project directory as it is (native Linux, or Docker where the
//! project is bind-mounted at `/work`). The WSL mirror (ext4 copy, rsync back) is
//! [`crate::wsl_mirror::WslMirror`].

use std::path::{Component, Path, PathBuf};

use anyhow::{Result, bail};
use indie_exec::{BackendKind, CancelToken};
use indie_project::{MirrorMode, Project};
use serde::Serialize;

/// A prepared working directory: the project as the Linux tools see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkdirHandle {
    /// Which [`LinuxWorkdir`] made it (`pass-through`, `wsl-mirror`).
    pub kind: String,
    /// The project root on the host. Results are synced back below this directory.
    pub host_root: PathBuf,
    /// The project root as the Linux tools see it (POSIX, absolute): `/work` in Docker, the
    /// mirror directory in WSL, the project path itself on a Linux host.
    pub linux_root: String,
}

impl WorkdirHandle {
    /// Host path to Linux path. `None` when the path is outside the project.
    pub fn host_to_linux(&self, host: &Path) -> Option<String> {
        let rel = host.strip_prefix(&self.host_root).ok()?;
        let mut out = self.linux_root.trim_end_matches('/').to_string();
        for c in rel.components() {
            match c {
                Component::Normal(part) => {
                    out.push('/');
                    out.push_str(&part.to_string_lossy());
                }
                Component::CurDir => {}
                _ => return None,
            }
        }
        if out.is_empty() {
            out.push('/');
        }
        Some(out)
    }

    /// Linux path to host path, for paths the tools print. `None` when the path is outside
    /// the workdir or tries to climb out of it with `..`.
    pub fn linux_to_host(&self, linux: &str) -> Option<PathBuf> {
        let root = self.linux_root.trim_end_matches('/');
        let rest = if linux == root || (root.is_empty() && linux == "/") {
            ""
        } else {
            linux.strip_prefix(root)?.strip_prefix('/')?
        };
        let mut out = self.host_root.clone();
        for part in rest.split('/').filter(|p| !p.is_empty() && *p != ".") {
            if part == ".." {
                return None;
            }
            out.push(part);
        }
        Some(out)
    }
}

/// Prepares the project for a flow run and brings results back to the host.
pub trait LinuxWorkdir: Send + Sync {
    fn id(&self) -> &str;

    /// Makes the project available to the Linux tools. For a mirror this copies the sources;
    /// it must be cancellable.
    fn prepare(&self, project: &Project, cancel: &CancelToken) -> Result<WorkdirHandle>;

    /// Copies `paths` (relative to the workdir root) from the host project into the workdir.
    /// A flow calls it after writing generated inputs (config, SDC, shim) into the host run
    /// directory: a copying workdir (the WSL mirror) does not see files written after `prepare`.
    /// The default only checks the paths, which is right when the workdir is the project itself.
    fn push(
        &self,
        _handle: &WorkdirHandle,
        paths: &[PathBuf],
        _cancel: &CancelToken,
    ) -> Result<()> {
        paths.iter().try_for_each(|p| ensure_relative_inside(p))
    }

    /// Copies `paths` (relative to the workdir root, e.g. `runs/flow/20261127-101500`) back
    /// into the host project. Called after a run, also after a failed or cancelled one, so the
    /// logs and reports of the steps that did run reach the host.
    fn sync_back(&self, handle: &WorkdirHandle, paths: &[PathBuf]) -> Result<()>;

    /// Removes what `prepare` created, if anything. The default does nothing.
    fn cleanup(&self, _handle: &WorkdirHandle) -> Result<()> {
        Ok(())
    }
}

/// Which workdir a flow run uses and why (shown by `indie doctor` and `indie flow --dry-run`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkdirChoice {
    /// `wsl-mirror` or `pass-through` (the [`WorkdirHandle::kind`] it will produce).
    pub strategy: &'static str,
    pub reason: String,
}

impl WorkdirChoice {
    pub fn is_mirror(&self) -> bool {
        self.strategy == crate::wsl_mirror::KIND
    }
}

/// Picks the workdir for a flow whose Linux tool runs on `kind`, for a project that is at
/// `linux_project` as that backend sees it. Only the WSL backend ever mirrors (ADR-008):
/// `auto` mirrors a project on a Windows drive (`/mnt/<drive>`, served by 9p) and leaves one on
/// the distro's own disk alone.
pub fn choose_workdir(kind: BackendKind, mode: MirrorMode, linux_project: &str) -> WorkdirChoice {
    let (mirror, reason) = match (kind, mode) {
        (BackendKind::Wsl, MirrorMode::Always) => {
            (true, "[backends.wsl] mirror = \"always\"".to_string())
        }
        (BackendKind::Wsl, MirrorMode::Never) => (
            false,
            format!("[backends.wsl] mirror = \"never\": runs on {linux_project} as it is"),
        ),
        (BackendKind::Wsl, MirrorMode::Auto) if on_windows_drive(linux_project) => (
            true,
            format!("the project is on a Windows drive ({linux_project}), which WSL reads slowly"),
        ),
        (BackendKind::Wsl, MirrorMode::Auto) => (
            false,
            format!("the project is already on the distro's own disk ({linux_project})"),
        ),
        (k, _) => (false, format!("the {k} backend runs the project in place")),
    };
    WorkdirChoice {
        strategy: if mirror {
            crate::wsl_mirror::KIND
        } else {
            "pass-through"
        },
        reason,
    }
}

/// `/mnt/<letter>` or below it.
fn on_windows_drive(linux: &str) -> bool {
    let b = linux.as_bytes();
    linux.starts_with("/mnt/")
        && b.get(5).is_some_and(u8::is_ascii_alphabetic)
        && b.get(6).is_none_or(|c| *c == b'/')
}

/// Rejects absolute paths and `..`: a sync list must stay inside the workdir.
pub fn ensure_relative_inside(path: &Path) -> Result<()> {
    if path.is_absolute() || path.has_root() {
        bail!("{} is not relative to the workdir", path.display());
    }
    for c in path.components() {
        match c {
            Component::Normal(_) | Component::CurDir => {}
            _ => bail!("{} leaves the workdir", path.display()),
        }
    }
    Ok(())
}

/// Uses the project directory as it is. Nothing is copied, so `sync_back` has nothing to do.
#[derive(Debug, Clone)]
pub struct PassThrough {
    /// The project root as the Linux tools see it, or `None` to use the host path (a Linux
    /// host).
    linux_root: Option<String>,
}

impl PassThrough {
    /// A Linux host: the Linux path is the host path. Fails in `prepare` on other hosts.
    pub fn native() -> Self {
        Self { linux_root: None }
    }

    /// The Docker backend, which mounts the project at `/work`.
    pub fn docker() -> Self {
        Self {
            linux_root: Some(indie_exec::docker::WORK_DIR.to_string()),
        }
    }

    /// Any backend that shows the project at a fixed Linux path.
    pub fn at(linux_root: impl Into<String>) -> Self {
        Self {
            linux_root: Some(linux_root.into()),
        }
    }
}

impl LinuxWorkdir for PassThrough {
    fn id(&self) -> &str {
        "pass-through"
    }

    fn prepare(&self, project: &Project, cancel: &CancelToken) -> Result<WorkdirHandle> {
        if cancel.is_cancelled() {
            bail!("cancelled");
        }
        let host_root = project.root().to_path_buf();
        let linux_root = match &self.linux_root {
            Some(r) => r.clone(),
            None => {
                if !cfg!(unix) {
                    bail!(
                        "pass-through without a mount point needs a Linux host; this host is {}. Use the Docker backend or the WSL mirror",
                        std::env::consts::OS
                    );
                }
                host_root.to_string_lossy().into_owned()
            }
        };
        Ok(WorkdirHandle {
            kind: self.id().into(),
            host_root,
            linux_root,
        })
    }

    fn sync_back(&self, _handle: &WorkdirHandle, paths: &[PathBuf]) -> Result<()> {
        for p in paths {
            ensure_relative_inside(p)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn handle() -> WorkdirHandle {
        WorkdirHandle {
            kind: "pass-through".into(),
            host_root: std::env::temp_dir().join("chip"),
            linux_root: "/work".into(),
        }
    }

    #[test]
    fn paths_map_both_ways_and_stay_inside() {
        let h = handle();
        let run = h.host_root.join("runs").join("flow").join("20261127-1");
        assert_eq!(h.host_to_linux(&run).unwrap(), "/work/runs/flow/20261127-1");
        assert_eq!(h.host_to_linux(&h.host_root).unwrap(), "/work");
        assert_eq!(h.host_to_linux(&std::env::temp_dir().join("other")), None);

        assert_eq!(h.linux_to_host("/work").unwrap(), h.host_root);
        assert_eq!(
            h.linux_to_host("/work/runs/flow/x/final.gds").unwrap(),
            h.host_root
                .join("runs")
                .join("flow")
                .join("x")
                .join("final.gds")
        );
        assert_eq!(h.linux_to_host("/workshop/x"), None);
        assert_eq!(h.linux_to_host("/work/../etc/passwd"), None);
        assert_eq!(h.linux_to_host("/tmp/x"), None);
    }

    #[test]
    fn pass_through_docker_prepares_without_copying_and_syncs_nothing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("indie.toml"),
            "[project]\nname = \"p\"\ntop = \"t\"\n",
        )
        .unwrap();
        let project = Project::load(dir.path()).unwrap();
        let wd = PassThrough::docker();
        let h = wd.prepare(&project, &CancelToken::new()).unwrap();
        assert_eq!(h.linux_root, "/work");
        assert_eq!(h.host_root, project.root());
        assert_eq!(h.kind, "pass-through");
        wd.sync_back(&h, &[PathBuf::from("runs/flow/x")]).unwrap();
        wd.cleanup(&h).unwrap();
        assert!(wd.sync_back(&h, &[PathBuf::from("../escape")]).is_err());
        assert!(wd.sync_back(&h, &[PathBuf::from("/etc")]).is_err());

        let cancel = CancelToken::new();
        cancel.cancel();
        assert!(wd.prepare(&project, &cancel).is_err());
    }

    #[test]
    fn only_the_wsl_backend_mirrors_and_auto_means_a_windows_drive() {
        use BackendKind::*;
        use MirrorMode::*;
        let mirror = |k, m, p| choose_workdir(k, m, p).is_mirror();
        assert!(mirror(Wsl, Auto, "/mnt/f/Projects/chip"));
        assert!(mirror(Wsl, Auto, "/mnt/c"));
        assert!(!mirror(Wsl, Auto, "/home/u/chip"));
        assert!(!mirror(Wsl, Auto, "/mnt/wsl/x"), "not a drive letter");
        assert!(!mirror(Wsl, Auto, "/mnt/fx/chip"));
        assert!(mirror(Wsl, Always, "/home/u/chip"));
        assert!(!mirror(Wsl, Never, "/mnt/f/chip"));
        for k in [Docker, Native] {
            for m in [Auto, Always, Never] {
                let c = choose_workdir(k, m, "/mnt/f/chip");
                assert_eq!(c.strategy, "pass-through", "{k} {m:?}");
                assert!(c.reason.contains(&k.to_string()), "{}", c.reason);
            }
        }
        assert!(
            choose_workdir(Wsl, Auto, "/mnt/f/chip")
                .reason
                .contains("Windows drive")
        );
        assert!(
            choose_workdir(Wsl, Never, "/mnt/f/chip")
                .reason
                .contains("never")
        );
    }

    #[test]
    fn native_pass_through_is_for_linux_hosts_only() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("indie.toml"),
            "[project]\nname = \"p\"\ntop = \"t\"\n",
        )
        .unwrap();
        let project = Project::load(dir.path()).unwrap();
        let r = PassThrough::native().prepare(&project, &CancelToken::new());
        if cfg!(unix) {
            assert_eq!(
                r.unwrap().linux_root,
                project.root().to_string_lossy().as_ref()
            );
        } else {
            assert!(r.unwrap_err().to_string().contains("Linux host"));
        }
    }
}
