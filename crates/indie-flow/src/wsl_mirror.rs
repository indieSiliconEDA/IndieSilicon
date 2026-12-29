//! The WSL mirror `LinuxWorkdir` (ADR-008): copy the project onto the distro's ext4 disk, run
//! there, sync results back.
//!
//! * `prepare` mirrors the project sources into `~/.indie/work/<project-hash>/` with `rsync`
//!   (incremental, `--delete`), or with a `tar` archive when the distro has no `rsync`.
//! * `push` copies files the flow generated on the host (config, SDC, shim) into the mirror.
//! * `sync_back` copies listed relative paths (a run directory) back to the host project.
//! * `cleanup` and `prune_stale_mirrors` remove mirrors. Nothing outside
//!   `~/.indie/work/<16 hex digits>/` is ever created or deleted.
//!
//! Every command is `wsl.exe -d <distro> --cd / -e <program> <args...>` with an argument vector
//! (never a shell string), run through `indie_exec::process::run_command`, which can cancel and
//! kills the whole process tree.

use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use indie_exec::process::{Output, run_command};
use indie_exec::wsl::windows_to_wsl;
use indie_exec::{Backend, CancelToken, WslBackend};
use indie_project::Project;

use crate::workdir::{LinuxWorkdir, WorkdirHandle, ensure_relative_inside};

/// `WorkdirHandle::kind` of a mirror.
pub const KIND: &str = "wsl-mirror";

/// Directories (at the project root) and names (at any depth) that are never mirrored.
/// `runs/` holds the results, which come back through `sync_back`, not go out.
const ROOT_EXCLUDES: &[&str] = &["runs", ".indie"];
const ANY_EXCLUDES: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".scratch",
    "*.vcd",
    "*.fst",
];

/// Archive used by the `tar` fallback, created inside the mirror folder and removed after use.
const XFER: &str = ".indie-xfer.tar";

/// Upper bound for one copy, so a hung `wsl.exe` cannot block a run forever.
const COPY_TIMEOUT: Duration = Duration::from_secs(1800);
const QUICK_TIMEOUT: Duration = Duration::from_secs(60);

/// Runs `program args` in the distro. Tests replace it with a fake so no `wsl.exe` is started.
type Runner = Arc<dyn Fn(&str, &[String]) -> Result<Output> + Send + Sync>;

/// Mirrors a project into a WSL distro's own filesystem.
pub struct WslMirror {
    backend: WslBackend,
    distro: String,
    home: OnceLock<String>,
    rsync: OnceLock<bool>,
    runner: Option<Runner>,
}

impl std::fmt::Debug for WslMirror {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WslMirror")
            .field("distro", &self.distro)
            .finish()
    }
}

impl WslMirror {
    pub fn new(distro: impl Into<String>) -> Self {
        let distro = distro.into();
        Self {
            backend: WslBackend::with_distro(distro.clone()),
            distro,
            home: OnceLock::new(),
            rsync: OnceLock::new(),
            runner: None,
        }
    }

    /// Sends every distro command to `runner` instead of `wsl.exe` (tests).
    pub fn with_runner(
        mut self,
        runner: impl Fn(&str, &[String]) -> Result<Output> + Send + Sync + 'static,
    ) -> Self {
        self.runner = Some(Arc::new(runner));
        self
    }

    /// The distro `indie-exec` would pick (`INDIE_WSL_DISTRO`, else the first usable one).
    pub fn detect() -> Result<Self> {
        let backend = WslBackend::detect();
        let distro = backend
            .distro()
            .ok_or_else(|| anyhow!("no WSL distro found for the mirror"))?;
        Ok(Self::new(distro))
    }

    /// Uses the `tar` fallback even when the distro has `rsync`.
    pub fn without_rsync(self) -> Self {
        let _ = self.rsync.set(false);
        self
    }

    /// Pretends the distro has `rsync` without asking it (tests; the flow tests are Windows only).
    #[cfg(all(test, windows))]
    fn with_rsync(self) -> Self {
        let _ = self.rsync.set(true);
        self
    }

    /// Fixes the distro user's home directory instead of asking the distro (tests).
    pub fn with_home(self, home: impl Into<String>) -> Self {
        let _ = self.home.set(home.into());
        self
    }

    /// `~/.indie/work` in the distro, as an absolute path.
    pub fn work_root(&self) -> Result<String> {
        Ok(work_root(&self.home()?))
    }

    fn home(&self) -> Result<String> {
        if let Some(h) = self.home.get() {
            return Ok(h.clone());
        }
        let out = self.run(
            "printenv",
            &["HOME".into()],
            &CancelToken::new(),
            QUICK_TIMEOUT,
        )?;
        let home = out.stdout.trim().to_string();
        if !home.starts_with('/') || home == "/" || home.split('/').any(|p| p == "..") {
            bail!(
                "the distro {} reports an unusable HOME '{home}'",
                self.distro
            );
        }
        Ok(self.home.get_or_init(|| home).clone())
    }

    fn has_rsync(&self) -> bool {
        *self
            .rsync
            .get_or_init(|| self.backend.which("rsync").is_some())
    }

    fn run(
        &self,
        program: &str,
        args: &[String],
        cancel: &CancelToken,
        timeout: Duration,
    ) -> Result<Output> {
        let out = match &self.runner {
            Some(run) => run(program, args)?,
            None => {
                let cmd = self.backend.command(program, args, "/");
                run_command(cmd, Some(timeout), cancel, &|_, _| {}, &|l| {
                    self.backend.keep_stderr_line(l)
                })
                .with_context(|| format!("running {program} in {}", self.distro))?
            }
        };
        if out.cancelled {
            bail!("cancelled");
        }
        if out.timed_out {
            bail!("{program} in {} timed out", self.distro);
        }
        if !out.success() {
            let err = out.stderr.trim();
            let start = err.char_indices().rev().nth(399).map_or(0, |(i, _)| i);
            let tail = &err[start..];
            bail!("{program} in {} failed: {tail}", self.distro);
        }
        Ok(out)
    }

    fn host_wsl(&self, host: &Path) -> Result<String> {
        windows_to_wsl(&host.to_string_lossy(), Some(&self.distro))
            .ok_or_else(|| anyhow!("{} cannot be mapped into WSL", host.display()))
    }

    /// The handle's mirror directory, after checking it is one of ours.
    fn checked_mirror(&self, handle: &WorkdirHandle) -> Result<String> {
        if handle.kind != KIND {
            bail!("{} is not a WSL mirror handle", handle.kind);
        }
        guard_mirror(&self.home()?, &handle.linux_root)?;
        Ok(handle.linux_root.clone())
    }

    /// Mirrors the project sources at `src` (a WSL path) into `mirror`. Returns the names rsync
    /// transferred (empty for the tar fallback, which always copies everything).
    pub fn mirror_sources(
        &self,
        src: &str,
        mirror: &str,
        cancel: &CancelToken,
    ) -> Result<Vec<String>> {
        guard_mirror(&self.home()?, mirror)?;
        let mkdir = ["-p".to_string(), "--".into(), mirror.into()];
        self.run("mkdir", &mkdir, cancel, QUICK_TIMEOUT)?;
        if self.has_rsync() {
            let args = rsync_mirror_args(src, mirror);
            let out = self.run("rsync", &args, cancel, COPY_TIMEOUT)?;
            return Ok(out
                .stdout
                .lines()
                .filter(|l| !l.is_empty() && !l.ends_with('/'))
                .map(str::to_string)
                .collect());
        }
        // Not incremental: start from an empty mirror so deleted sources disappear.
        self.remove_mirror(mirror, cancel)?;
        self.run("mkdir", &mkdir, cancel, QUICK_TIMEOUT)?;
        let tarball = format!("{mirror}/{XFER}");
        let res = self
            .run("tar", &tar_pack_args(&tarball, src), cancel, COPY_TIMEOUT)
            .and_then(|_| {
                self.run(
                    "tar",
                    &tar_unpack_args(&tarball, mirror),
                    cancel,
                    COPY_TIMEOUT,
                )
            });
        self.remove_file(&tarball);
        res.map(|_| Vec::new())
    }

    fn remove_mirror(&self, mirror: &str, cancel: &CancelToken) -> Result<()> {
        guard_mirror(&self.home()?, mirror)?;
        let args = ["-rf".to_string(), "--".into(), mirror.into()];
        self.run("rm", &args, cancel, COPY_TIMEOUT)?;
        Ok(())
    }

    /// Best effort: the archive lives in the mirror folder, so `prune` collects what is left.
    fn remove_file(&self, path: &str) {
        let args = ["-f".to_string(), "--".into(), path.into()];
        let _ = self.run("rm", &args, &CancelToken::new(), QUICK_TIMEOUT);
    }

    fn copy_rels(
        &self,
        handle: &WorkdirHandle,
        to_mirror: bool,
        paths: &[PathBuf],
        cancel: &CancelToken,
    ) -> Result<()> {
        let mirror = self.checked_mirror(handle)?;
        let rels = posix_rels(paths)?;
        if rels.is_empty() {
            return Ok(());
        }
        let host = self.host_wsl(&handle.host_root)?;
        let (from, to) = if to_mirror {
            (host, mirror.clone())
        } else {
            (mirror.clone(), host)
        };
        if self.has_rsync() {
            let args = rsync_copy_args(&from, &to, &rels);
            return self.run("rsync", &args, cancel, COPY_TIMEOUT).map(|_| ());
        }
        let tarball = format!("{mirror}/{XFER}");
        let res = self
            .run(
                "tar",
                &tar_pack_rels_args(&tarball, &from, &rels),
                cancel,
                COPY_TIMEOUT,
            )
            .and_then(|_| self.run("tar", &tar_unpack_args(&tarball, &to), cancel, COPY_TIMEOUT));
        self.remove_file(&tarball);
        res.map(|_| ())
    }

    /// [`LinuxWorkdir::sync_back`] with a caller-supplied cancel token. The trait method uses a
    /// fresh token on purpose: it runs after a cancelled run and must still bring the logs back.
    pub fn sync_back_with(
        &self,
        handle: &WorkdirHandle,
        paths: &[PathBuf],
        cancel: &CancelToken,
    ) -> Result<()> {
        self.copy_rels(handle, false, paths, cancel)
    }

    /// The mirrors not used for `max_age`, without removing anything. Only direct children of
    /// `~/.indie/work` named like a project hash are listed.
    pub fn stale_mirrors(&self, max_age: Duration) -> Result<Vec<String>> {
        let home = self.home()?;
        let args = prune_find_args(&work_root(&home), max_age);
        let found = self.run("find", &args, &CancelToken::new(), QUICK_TIMEOUT)?;
        Ok(found
            .stdout
            .lines()
            .map(str::trim)
            // A name that does not pass the guard is not ours: leave it alone.
            .filter(|l| guard_mirror(&home, l).is_ok())
            .map(str::to_string)
            .collect())
    }

    /// Removes mirrors not used for `max_age` (`indie runs prune --wsl-mirrors`). Returns the
    /// removed directories.
    pub fn prune_stale_mirrors(&self, max_age: Duration) -> Result<Vec<String>> {
        let cancel = CancelToken::new();
        let stale = self.stale_mirrors(max_age)?;
        for dir in &stale {
            self.remove_mirror(dir, &cancel)?;
        }
        Ok(stale)
    }
}

impl LinuxWorkdir for WslMirror {
    fn id(&self) -> &str {
        KIND
    }

    fn prepare(&self, project: &Project, cancel: &CancelToken) -> Result<WorkdirHandle> {
        if cancel.is_cancelled() {
            bail!("cancelled");
        }
        let host_root = project.root().to_path_buf();
        let src = self.host_wsl(&host_root)?;
        let mirror = mirror_dir(&self.home()?, &project_hash(&host_root));
        self.mirror_sources(&src, &mirror, cancel)?;
        // The folder's mtime is "last used", which `prune_stale_mirrors` reads.
        self.run(
            "touch",
            &["--".to_string(), mirror.clone()],
            cancel,
            QUICK_TIMEOUT,
        )?;
        Ok(WorkdirHandle {
            kind: KIND.into(),
            host_root,
            linux_root: mirror,
        })
    }

    fn push(&self, handle: &WorkdirHandle, paths: &[PathBuf], cancel: &CancelToken) -> Result<()> {
        self.copy_rels(handle, true, paths, cancel)
    }

    fn sync_back(&self, handle: &WorkdirHandle, paths: &[PathBuf]) -> Result<()> {
        self.copy_rels(handle, false, paths, &CancelToken::new())
    }

    fn cleanup(&self, handle: &WorkdirHandle) -> Result<()> {
        let mirror = self.checked_mirror(handle)?;
        self.remove_mirror(&mirror, &CancelToken::new())
    }
}

// ------------------------------------------------------------------ pure helpers (tested)

/// FNV-1a over the normalized project path: stable across Rust versions, unlike `DefaultHasher`.
pub fn project_hash(root: &Path) -> String {
    let s = root.to_string_lossy();
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    let s = s.replace('\\', "/").to_lowercase();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.trim_end_matches('/').bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

pub fn work_root(home: &str) -> String {
    format!("{}/.indie/work", home.trim_end_matches('/'))
}

pub fn mirror_dir(home: &str, hash: &str) -> String {
    format!("{}/{hash}", work_root(home))
}

/// Accepts only `<home>/.indie/work/<16 lowercase hex digits>`: the one shape this module
/// creates. Everything that deletes or writes into a mirror goes through this first.
pub fn guard_mirror(home: &str, path: &str) -> Result<()> {
    let work = work_root(home);
    let name = path
        .strip_prefix(&work)
        .and_then(|r| r.strip_prefix('/'))
        .ok_or_else(|| anyhow!("{path} is not inside {work}"))?;
    if name.len() != 16 || !name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        bail!("{path} is not a mirror folder of {work}");
    }
    Ok(())
}

/// Relative paths as POSIX strings. Rejects anything that leaves the workdir and the empty
/// path (which would mean the whole project root).
pub fn posix_rels(paths: &[PathBuf]) -> Result<Vec<String>> {
    paths
        .iter()
        .map(|p| {
            ensure_relative_inside(p)?;
            let parts: Vec<_> = p
                .components()
                .filter_map(|c| match c {
                    Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect();
            if parts.is_empty() {
                bail!(
                    "'{}' names the whole workdir, not a path inside it",
                    p.display()
                );
            }
            Ok(parts.join("/"))
        })
        .collect()
}

fn rsync_mirror_args(src: &str, mirror: &str) -> Vec<String> {
    // No --delete-excluded: what is excluded stays untouched on the mirror side (pushed runs).
    let mut a: Vec<String> = ["-rlt", "--delete", "--out-format=%n"]
        .map(String::from)
        .into();
    a.extend(ROOT_EXCLUDES.iter().map(|e| format!("--exclude=/{e}")));
    a.extend(ANY_EXCLUDES.iter().map(|e| format!("--exclude={e}")));
    a.extend(["--".into(), format!("{src}/"), format!("{mirror}/")]);
    a
}

/// Copies `rels` (relative to the roots) from `from` to `to`, creating parent folders (`-R`
/// with the `/./` anchor). No excludes and no `--delete`: the caller named exactly what moves.
fn rsync_copy_args(from: &str, to: &str, rels: &[String]) -> Vec<String> {
    let mut a: Vec<String> = ["-rltR", "--ignore-missing-args", "--"]
        .map(String::from)
        .into();
    a.extend(
        rels.iter()
            .map(|r| format!("{}/./{r}", from.trim_end_matches('/'))),
    );
    a.push(format!("{}/", to.trim_end_matches('/')));
    a
}

fn tar_pack_args(tarball: &str, src: &str) -> Vec<String> {
    let mut a: Vec<String> = ["-c", "-f", tarball, "-C", src, "--anchored"]
        .map(String::from)
        .into();
    a.extend(ROOT_EXCLUDES.iter().map(|e| format!("--exclude=./{e}")));
    a.push("--no-anchored".into());
    a.extend(ANY_EXCLUDES.iter().map(|e| format!("--exclude={e}")));
    a.push(".".into());
    a
}

fn tar_pack_rels_args(tarball: &str, root: &str, rels: &[String]) -> Vec<String> {
    let mut a: Vec<String> = [
        "-c",
        "--ignore-failed-read",
        "-f",
        tarball,
        "-C",
        root,
        "--",
    ]
    .map(String::from)
    .into();
    a.extend(rels.iter().cloned());
    a
}

fn tar_unpack_args(tarball: &str, dest: &str) -> Vec<String> {
    [
        "-x",
        "--no-same-owner",
        "--no-same-permissions",
        "-f",
        tarball,
        "-C",
        dest,
    ]
    .map(String::from)
    .into()
}

fn prune_find_args(work: &str, max_age: Duration) -> Vec<String> {
    let minutes = max_age.as_secs().div_ceil(60).max(1);
    [
        work,
        "-mindepth",
        "1",
        "-maxdepth",
        "1",
        "-type",
        "d",
        "-mmin",
        &format!("+{minutes}"),
    ]
    .map(String::from)
    .into()
}

#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod tests;
