//! The engine (the Linux side of the toolchain): WSL2 status and enabling, importing the
//! engine rootfs as a WSL distro, pulling the engine Docker image, rolling back to the previous
//! engine, and the list of things the uninstaller may remove.
//!
//! Everything that touches the system goes through [`Runner`] (argument vectors, process-tree
//! kill on cancel), so the logic is tested with a fake runner. Nothing here deletes a project
//! or a distro it did not create: removal only accepts names recorded in `engine.json` that
//! start with [`DISTRO_PREFIX`] (never `Ubuntu` or `docker-desktop`).
//!
//! `engine.json` lives in the tools directory and keeps the current and the previous engine.
//! Projects are never touched by an engine change (ADR-008): they live in the host file system,
//! and a flow's mirror is copied from there.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use indie_exec::CancelToken;
use indie_exec::runner::Runner;
use indie_exec::wsl::parse_distro_list;
use serde::{Deserialize, Serialize};

use crate::DEFAULT_BUNDLE;
use crate::install::Installer;

pub const RECORD_FILE: &str = "engine.json";
/// Every distro the app creates starts with this; removal refuses anything else.
pub const DISTRO_PREFIX: &str = "indie-engine-";

const WSL_QUICK: Duration = Duration::from_secs(20);
const WSL_ENABLE: Duration = Duration::from_secs(20 * 60);
const WSL_IMPORT: Duration = Duration::from_secs(30 * 60);
const DOCKER_PULL: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct EngineError(pub String);

type Result<T> = std::result::Result<T, EngineError>;

fn err<T>(m: impl Into<String>) -> Result<T> {
    Err(EngineError(m.into()))
}

fn s(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

// ----------------------------------------------------------------------------------- WSL

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WslState {
    /// Not Windows: nothing to enable.
    NotWindows,
    /// `wsl.exe` is missing or says WSL is not installed.
    NotInstalled,
    /// `wsl --status` answered.
    Ready,
}

pub fn wsl_state(runner: &dyn Runner, os: &str) -> WslState {
    if os != "windows" {
        return WslState::NotWindows;
    }
    match runner.run("wsl.exe", &s(&["--status"]), WSL_QUICK, &CancelToken::new()) {
        Ok(o) if o.success() && !o.stdout.trim().is_empty() => WslState::Ready,
        _ => WslState::NotInstalled,
    }
}

/// Installed distros (`wsl -l -q`), empty when WSL is not usable.
pub fn wsl_distros(runner: &dyn Runner) -> Vec<String> {
    match runner.run("wsl.exe", &s(&["-l", "-q"]), WSL_QUICK, &CancelToken::new()) {
        Ok(o) if o.success() => parse_distro_list(o.stdout.as_bytes()),
        _ => Vec::new(),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct EnableOutcome {
    pub ok: bool,
    /// Windows needs a restart before WSL2 works.
    pub needs_reboot: bool,
    /// The command was refused for lack of administrator rights.
    pub needs_admin: bool,
    pub output: String,
}

/// `wsl --install --no-distribution`: turns on the WSL2 Windows features without installing a
/// distro. Call it only after the user clicked the button that explains the restart.
/// Not run on the development machine: tested with fakes only.
pub fn wsl_enable(runner: &dyn Runner, cancel: &CancelToken) -> Result<EnableOutcome> {
    let o = runner
        .run(
            "wsl.exe",
            &s(&["--install", "--no-distribution"]),
            WSL_ENABLE,
            cancel,
        )
        .map_err(EngineError)?;
    if o.cancelled {
        return err("cancelled");
    }
    let text = format!("{}{}", o.stdout, o.stderr);
    let lower = text.to_lowercase();
    let needs_admin = !o.success()
        && (lower.contains("elevat")
            || lower.contains("administrator")
            || lower.contains("access is denied"));
    Ok(EnableOutcome {
        ok: o.success() || o.exit_code == Some(3010),
        // A first enable always needs one restart; 3010 is Windows' "restart required".
        needs_reboot: o.success() || o.exit_code == Some(3010) || lower.contains("restart"),
        needs_admin,
        output: text.trim().to_string(),
    })
}

// ----------------------------------------------------------------------------- the record

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineKind {
    Wsl,
    Docker,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Engine {
    pub kind: EngineKind,
    /// The WSL distro name, or the Docker image.
    pub name: String,
    pub version: String,
    /// WSL only: the folder that holds the distro's disk.
    pub dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub current: Option<Engine>,
    pub previous: Option<Engine>,
}

pub fn load_record(tools_dir: &Path) -> Record {
    fs::read_to_string(tools_dir.join(RECORD_FILE))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_record(tools_dir: &Path, rec: &Record) -> Result<()> {
    fs::create_dir_all(tools_dir)
        .map_err(|e| EngineError(format!("{}: {e}", tools_dir.display())))?;
    let tmp = tools_dir.join(format!("{RECORD_FILE}.tmp"));
    let json = serde_json::to_string_pretty(rec).map_err(|e| EngineError(e.to_string()))?;
    fs::write(&tmp, json + "\n").map_err(|e| EngineError(format!("{}: {e}", tmp.display())))?;
    fs::rename(&tmp, tools_dir.join(RECORD_FILE)).map_err(|e| EngineError(e.to_string()))
}

/// Makes `new` current and the old current the rollback target. Returns the engine that fell
/// off the end (the old `previous`), which the caller may offer to remove.
fn push(rec: &mut Record, new: Engine) -> Option<Engine> {
    let dropped = rec.previous.take().filter(|p| p != &new);
    rec.previous = rec.current.take().filter(|c| c != &new);
    rec.current = Some(new);
    dropped
}

// -------------------------------------------------------------------------------- import

fn plain(v: &str, what: &str) -> Result<()> {
    let ok = !v.is_empty()
        && v.len() <= 200
        && !v.starts_with('-')
        && !v.chars().any(|c| c.is_control() || c.is_whitespace());
    if ok {
        Ok(())
    } else {
        err(format!(
            "{what} must be a plain name without spaces, got '{v}'"
        ))
    }
}

/// `indie-engine-<version>` with the version cut to letters, digits, `.`, `_` and `-`.
pub fn distro_name(version: &str) -> String {
    let v: String = version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '-'
            }
        })
        .take(40)
        .collect();
    format!("{DISTRO_PREFIX}{v}")
}

#[derive(Debug, Clone, Serialize)]
pub struct ChangeReport {
    pub engine: Engine,
    /// The engine that is no longer current or previous. Still installed; removing it is the
    /// user's decision ([`remove_engine`]).
    pub dropped: Option<Engine>,
}

/// Imports a rootfs tarball (`engine/export-wsl.sh`) as a new WSL2 distro named after
/// `version`. An existing distro is never replaced: a new version gets a new name, and the
/// old one stays as the rollback target.
pub fn import_wsl(
    runner: &dyn Runner,
    tools_dir: &Path,
    rootfs: &Path,
    version: &str,
    cancel: &CancelToken,
) -> Result<ChangeReport> {
    import_wsl_at(runner, tools_dir, tools_dir, rootfs, version, cancel)
}

/// [`import_wsl`] with the distro's disk under `install_root` (another drive, say), while the
/// record stays in `tools_dir`.
pub fn import_wsl_at(
    runner: &dyn Runner,
    tools_dir: &Path,
    install_root: &Path,
    rootfs: &Path,
    version: &str,
    cancel: &CancelToken,
) -> Result<ChangeReport> {
    plain(version, "version")?;
    let name = rootfs
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if !rootfs.is_file()
        || ![".tar", ".tar.gz", ".tgz", ".tar.xz"]
            .iter()
            .any(|e| name.ends_with(e))
    {
        return err(format!(
            "{} is not a rootfs archive (.tar, .tar.gz, .tgz or .tar.xz)",
            rootfs.display()
        ));
    }
    let distro = distro_name(version);
    if wsl_distros(runner)
        .iter()
        .any(|d| d.eq_ignore_ascii_case(&distro))
    {
        return err(format!(
            "a WSL distro named {distro} already exists; use a different version name"
        ));
    }
    let dir = install_root.join("wsl").join(&distro);
    fs::create_dir_all(&dir).map_err(|e| EngineError(format!("{}: {e}", dir.display())))?;
    let args = vec![
        "--import".to_string(),
        distro.clone(),
        dir.to_string_lossy().into_owned(),
        rootfs.to_string_lossy().into_owned(),
        "--version".to_string(),
        "2".to_string(),
    ];
    let o = runner
        .run("wsl.exe", &args, WSL_IMPORT, cancel)
        .map_err(EngineError)?;
    if !o.success() {
        let _ = fs::remove_dir(&dir); // only succeeds when empty
        return err(if o.cancelled {
            "cancelled".to_string()
        } else {
            format!(
                "wsl --import failed: {}",
                format!("{}{}", o.stdout, o.stderr).trim()
            )
        });
    }
    let engine = Engine {
        kind: EngineKind::Wsl,
        name: distro,
        version: version.to_string(),
        dir: Some(dir),
    };
    let mut rec = load_record(tools_dir);
    let dropped = push(&mut rec, engine.clone());
    save_record(tools_dir, &rec)?;
    Ok(ChangeReport { engine, dropped })
}

/// `docker pull <image>`. The image must be pinned by tag or digest (there is no `latest`).
pub fn pull_docker(
    runner: &dyn Runner,
    tools_dir: &Path,
    image: &str,
    cancel: &CancelToken,
) -> Result<ChangeReport> {
    plain(image, "image")?;
    let last = image.rsplit('/').next().unwrap_or(image);
    let version = match (image.split_once('@'), last.rsplit_once(':')) {
        (Some((_, digest)), _) => digest.chars().take(19).collect::<String>(),
        (None, Some((_, tag))) if tag != "latest" && !tag.is_empty() => tag.to_string(),
        _ => {
            return err(
                "pin the image with a tag or digest, for example ghcr.io/<owner>/<image>:2026.12.01-1 (no 'latest')",
            );
        }
    };
    let o = runner
        .run("docker", &s(&["pull", image]), DOCKER_PULL, cancel)
        .map_err(EngineError)?;
    if !o.success() {
        return err(if o.cancelled {
            "cancelled".to_string()
        } else {
            format!(
                "docker pull failed: {}",
                format!("{}{}", o.stdout, o.stderr).trim()
            )
        });
    }
    let engine = Engine {
        kind: EngineKind::Docker,
        name: image.to_string(),
        version,
        dir: None,
    };
    let mut rec = load_record(tools_dir);
    let dropped = push(&mut rec, engine.clone());
    save_record(tools_dir, &rec)?;
    Ok(ChangeReport { engine, dropped })
}

/// Switches back to the previous engine (twice undoes it). Nothing is deleted.
pub fn rollback(runner: &dyn Runner, tools_dir: &Path) -> Result<Engine> {
    let mut rec = load_record(tools_dir);
    let Some(prev) = rec.previous.take() else {
        return err("there is no previous engine to roll back to");
    };
    if prev.kind == EngineKind::Wsl && !wsl_distros(runner).iter().any(|d| d == &prev.name) {
        return err(format!(
            "the previous engine ({}) is no longer installed in WSL",
            prev.name
        ));
    }
    rec.previous = rec.current.take();
    rec.current = Some(prev.clone());
    save_record(tools_dir, &rec)?;
    Ok(prev)
}

/// Removes one engine the app created: `wsl --unregister` for a recorded `indie-engine-*`
/// distro, `docker image rm` for a recorded image. Anything else is refused.
pub fn remove_engine(runner: &dyn Runner, tools_dir: &Path, engine: &Engine) -> Result<()> {
    let mut rec = load_record(tools_dir);
    let recorded = [&rec.current, &rec.previous]
        .into_iter()
        .flatten()
        .any(|e| e == engine);
    if !recorded {
        return err(format!(
            "{} is not an engine this app installed",
            engine.name
        ));
    }
    let cancel = CancelToken::new();
    let o = match engine.kind {
        EngineKind::Wsl => {
            if !engine.name.starts_with(DISTRO_PREFIX) {
                return err(format!(
                    "refusing to remove '{}': not an indie engine distro",
                    engine.name
                ));
            }
            runner.run(
                "wsl.exe",
                &s(&["--unregister", &engine.name]),
                WSL_QUICK * 6,
                &cancel,
            )
        }
        EngineKind::Docker => runner.run(
            "docker",
            &s(&["image", "rm", &engine.name]),
            WSL_QUICK * 6,
            &cancel,
        ),
    }
    .map_err(EngineError)?;
    if !o.success() {
        return err(format!(
            "could not remove {}: {}",
            engine.name,
            format!("{}{}", o.stdout, o.stderr).trim()
        ));
    }
    if rec.current.as_ref() == Some(engine) {
        rec.current = None;
    }
    if rec.previous.as_ref() == Some(engine) {
        rec.previous = None;
    }
    if let Some(d) = &engine.dir
        && d.starts_with(tools_dir.join("wsl"))
    {
        let _ = fs::remove_dir(d);
    }
    save_record(tools_dir, &rec)
}

// ---------------------------------------------------------------------------- uninstall

#[derive(Debug, Clone, Serialize)]
pub struct PlanItem {
    /// `tools`, `wsl:<distro>` or `docker:<image>`; pass these to [`apply`].
    pub id: String,
    pub label: String,
    pub detail: String,
}

/// What the uninstaller may offer to remove. Projects are never in the list.
pub fn plan(tools_dir: &Path) -> Vec<PlanItem> {
    let mut items = Vec::new();
    let rec = load_record(tools_dir);
    for e in [&rec.current, &rec.previous].into_iter().flatten() {
        let (id, label) = match e.kind {
            EngineKind::Wsl => (format!("wsl:{}", e.name), format!("WSL distro {}", e.name)),
            EngineKind::Docker => (
                format!("docker:{}", e.name),
                format!("Docker image {}", e.name),
            ),
        };
        items.push(PlanItem {
            id,
            label,
            detail: format!("engine {}", e.version),
        });
    }
    if Installer::new(tools_dir.to_path_buf())
        .status(DEFAULT_BUNDLE)
        .is_ok_and(|st| st.current.is_some() || st.previous.is_some())
    {
        items.push(PlanItem {
            id: "tools".into(),
            label: format!("Tools in {}", tools_dir.display()),
            detail: "the downloaded OSS CAD Suite versions and partial downloads".into(),
        });
    }
    let pdks = tools_dir.join("pdks");
    if fs::read_dir(&pdks).is_ok_and(|mut d| d.next().is_some()) {
        items.push(PlanItem {
            id: "pdks".into(),
            label: format!("PDKs in {}", pdks.display()),
            detail: "the process design kits downloaded for the Docker engine".into(),
        });
    }
    items
}

#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub id: String,
    pub ok: bool,
    pub message: String,
}

/// Removes the chosen plan items. Unknown ids are reported, not guessed at.
pub fn apply(runner: &dyn Runner, tools_dir: &Path, ids: &[String]) -> Vec<Outcome> {
    let rec = load_record(tools_dir);
    ids.iter()
        .map(|id| {
            let res: Result<String> = if id == "tools" {
                Installer::new(tools_dir.to_path_buf())
                    .remove(DEFAULT_BUNDLE)
                    .map(|n| format!("freed {n} bytes"))
                    .map_err(|e| EngineError(e.to_string()))
            } else if id == "pdks" {
                let p = tools_dir.join("pdks");
                let n = crate::install::dir_size(&p);
                crate::install::remove_dir_if_exists(&p)
                    .map(|_| format!("freed {n} bytes"))
                    .map_err(|e| EngineError(e.to_string()))
            } else {
                let found = [&rec.current, &rec.previous]
                    .into_iter()
                    .flatten()
                    .find(|e| {
                        id == &format!("wsl:{}", e.name) && e.kind == EngineKind::Wsl
                            || id == &format!("docker:{}", e.name) && e.kind == EngineKind::Docker
                    });
                match found {
                    Some(e) => {
                        remove_engine(runner, tools_dir, e).map(|_| format!("removed {}", e.name))
                    }
                    None => err(format!("'{id}' is not in the uninstall plan")),
                }
            };
            match res {
                Ok(message) => Outcome {
                    id: id.clone(),
                    ok: true,
                    message,
                },
                Err(e) => Outcome {
                    id: id.clone(),
                    ok: false,
                    message: e.0,
                },
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use indie_exec::runner::{Canned, FakeRunner};

    use super::*;

    fn can(program: &'static str, prefix: &[&'static str], code: i32, out: &'static str) -> Canned {
        Canned {
            program,
            args_prefix: prefix.to_vec(),
            code,
            stdout: out,
        }
    }

    #[test]
    fn wsl_state_reads_status() {
        let ok = FakeRunner::new(vec![can("wsl.exe", &["--status"], 0, "Default Version: 2")]);
        assert_eq!(wsl_state(&ok, "windows"), WslState::Ready);
        assert_eq!(wsl_state(&ok, "linux"), WslState::NotWindows);
        let missing = FakeRunner::new(vec![]);
        assert_eq!(wsl_state(&missing, "windows"), WslState::NotInstalled);
        let off = FakeRunner::new(vec![can(
            "wsl.exe",
            &["--status"],
            1,
            "WSL is not installed",
        )]);
        assert_eq!(wsl_state(&off, "windows"), WslState::NotInstalled);
    }

    #[test]
    fn enable_uses_the_exact_argument_vector_and_asks_for_a_restart() {
        let r = FakeRunner::new(vec![can(
            "wsl.exe",
            &["--install"],
            0,
            "The requested operation is successful. Restart",
        )]);
        let o = wsl_enable(&r, &CancelToken::new()).unwrap();
        assert!(o.ok && o.needs_reboot && !o.needs_admin);
        assert_eq!(
            r.calls(),
            vec![vec!["wsl.exe", "--install", "--no-distribution"]]
        );
        let denied = FakeRunner::new(vec![can(
            "wsl.exe",
            &["--install"],
            1,
            "requires elevation",
        )]);
        let o = wsl_enable(&denied, &CancelToken::new()).unwrap();
        assert!(!o.ok && o.needs_admin && !o.needs_reboot);
        let reboot = FakeRunner::new(vec![can("wsl.exe", &["--install"], 3010, "")]);
        assert!(
            wsl_enable(&reboot, &CancelToken::new())
                .unwrap()
                .needs_reboot
        );
    }

    fn rootfs(dir: &Path) -> PathBuf {
        let p = dir.join("engine.tar.gz");
        fs::write(&p, b"x").unwrap();
        p
    }

    #[test]
    fn import_runs_one_vector_records_and_keeps_the_old_engine() {
        let tools = tempfile::tempdir().unwrap();
        let fs_ = rootfs(tools.path());
        let r = FakeRunner::new(vec![
            can("wsl.exe", &["-l"], 0, "Ubuntu\ndocker-desktop\n"),
            can("wsl.exe", &["--import"], 0, ""),
        ]);
        let c = CancelToken::new();
        let a = import_wsl(&r, tools.path(), &fs_, "2026.12.01-1", &c).unwrap();
        assert_eq!(a.engine.name, "indie-engine-2026.12.01-1");
        assert!(a.dropped.is_none());
        let import = &r.calls()[1];
        assert_eq!(
            &import[..3],
            ["wsl.exe", "--import", "indie-engine-2026.12.01-1"]
        );
        assert_eq!(
            &import[4..],
            [fs_.to_string_lossy().as_ref(), "--version", "2"]
        );
        let b = import_wsl(&r, tools.path(), &fs_, "2026.12.02-1", &c).unwrap();
        let rec = load_record(tools.path());
        assert_eq!(rec.current.as_ref().unwrap().version, "2026.12.02-1");
        assert_eq!(rec.previous.as_ref().unwrap().version, "2026.12.01-1");
        assert!(b.dropped.is_none());
        let third = import_wsl(&r, tools.path(), &fs_, "2026.12.03-1", &c).unwrap();
        assert_eq!(third.dropped.unwrap().version, "2026.12.01-1");
    }

    #[test]
    fn import_refuses_bad_input_and_existing_distros() {
        let tools = tempfile::tempdir().unwrap();
        let good = rootfs(tools.path());
        let c = CancelToken::new();
        let r = FakeRunner::new(vec![can("wsl.exe", &["-l"], 0, "indie-engine-1\n")]);
        let e = import_wsl(&r, tools.path(), &good, "1", &c).unwrap_err().0;
        assert!(e.contains("already exists"), "{e}");
        assert!(import_wsl(&r, tools.path(), &good, "--x", &c).is_err());
        assert!(import_wsl(&r, tools.path(), &good, "a b", &c).is_err());
        let notar = tools.path().join("x.txt");
        fs::write(&notar, "x").unwrap();
        assert!(import_wsl(&r, tools.path(), &notar, "2", &c).is_err());
        assert!(import_wsl(&r, tools.path(), &tools.path().join("missing.tar"), "2", &c).is_err());
        // Only the `-l -q` listing ran, never an import.
        assert!(r.calls().iter().all(|c| c[1] == "-l"));
    }

    #[test]
    fn a_failed_import_records_nothing() {
        let tools = tempfile::tempdir().unwrap();
        let f = rootfs(tools.path());
        let r = FakeRunner::new(vec![
            can("wsl.exe", &["-l"], 0, ""),
            can("wsl.exe", &["--import"], 1, "boom"),
        ]);
        assert!(
            import_wsl(&r, tools.path(), &f, "3", &CancelToken::new())
                .unwrap_err()
                .0
                .contains("boom")
        );
        assert_eq!(load_record(tools.path()), Record::default());
    }

    #[test]
    fn docker_image_must_be_pinned() {
        let tools = tempfile::tempdir().unwrap();
        let r = FakeRunner::new(vec![can("docker", &["pull"], 0, "")]);
        let c = CancelToken::new();
        assert!(pull_docker(&r, tools.path(), "ghcr.io/o/engine", &c).is_err());
        assert!(pull_docker(&r, tools.path(), "ghcr.io/o/engine:latest", &c).is_err());
        assert!(pull_docker(&r, tools.path(), "-v", &c).is_err());
        assert!(r.calls().is_empty());
        let ok = pull_docker(&r, tools.path(), "ghcr.io/o/engine:2026.12.01-1", &c).unwrap();
        assert_eq!(ok.engine.version, "2026.12.01-1");
        assert_eq!(
            r.calls(),
            vec![vec!["docker", "pull", "ghcr.io/o/engine:2026.12.01-1"]]
        );
    }

    #[test]
    fn rollback_swaps_and_needs_the_old_distro() {
        let tools = tempfile::tempdir().unwrap();
        let r = FakeRunner::new(vec![
            can("wsl.exe", &["-l"], 0, "indie-engine-1\nindie-engine-2\n"),
            can("wsl.exe", &["--import"], 0, ""),
        ]);
        assert!(rollback(&r, tools.path()).is_err());
        // Seed the record by hand: the fake lists both distros as present.
        save_record(
            tools.path(),
            &Record {
                current: Some(Engine {
                    kind: EngineKind::Wsl,
                    name: "indie-engine-2".into(),
                    version: "2".into(),
                    dir: None,
                }),
                previous: Some(Engine {
                    kind: EngineKind::Wsl,
                    name: "indie-engine-1".into(),
                    version: "1".into(),
                    dir: None,
                }),
            },
        )
        .unwrap();
        assert_eq!(rollback(&r, tools.path()).unwrap().version, "1");
        assert_eq!(load_record(tools.path()).previous.unwrap().version, "2");
        assert_eq!(rollback(&r, tools.path()).unwrap().version, "2");
        let gone = FakeRunner::new(vec![can("wsl.exe", &["-l"], 0, "Ubuntu\n")]);
        assert!(rollback(&gone, tools.path()).is_err());
    }

    #[test]
    fn removal_only_touches_recorded_indie_engines() {
        let tools = tempfile::tempdir().unwrap();
        let mine = Engine {
            kind: EngineKind::Wsl,
            name: "indie-engine-1".into(),
            version: "1".into(),
            dir: None,
        };
        save_record(
            tools.path(),
            &Record {
                current: Some(mine.clone()),
                previous: None,
            },
        )
        .unwrap();
        let r = FakeRunner::new(vec![can("wsl.exe", &["--unregister"], 0, "")]);
        let ubuntu = Engine {
            name: "Ubuntu".into(),
            ..mine.clone()
        };
        assert!(remove_engine(&r, tools.path(), &ubuntu).is_err());
        let sneaky = Engine {
            name: "Ubuntu".into(),
            ..mine.clone()
        };
        save_record(
            tools.path(),
            &Record {
                current: Some(sneaky.clone()),
                previous: None,
            },
        )
        .unwrap();
        assert!(
            remove_engine(&r, tools.path(), &sneaky).is_err(),
            "even a recorded non-indie name is refused"
        );
        assert!(r.calls().is_empty());
        save_record(
            tools.path(),
            &Record {
                current: Some(mine.clone()),
                previous: None,
            },
        )
        .unwrap();
        let out = apply(
            &r,
            tools.path(),
            &["wsl:indie-engine-1".into(), "wsl:Ubuntu".into()],
        );
        assert!(out[0].ok, "{out:?}");
        assert!(!out[1].ok);
        assert_eq!(
            r.calls(),
            vec![vec!["wsl.exe", "--unregister", "indie-engine-1"]]
        );
        assert_eq!(load_record(tools.path()).current, None);
    }

    #[test]
    fn plan_lists_engines_and_tools() {
        let tools = tempfile::tempdir().unwrap();
        assert!(plan(tools.path()).is_empty());
        let e = Engine {
            kind: EngineKind::Docker,
            name: "img:1".into(),
            version: "1".into(),
            dir: None,
        };
        save_record(
            tools.path(),
            &Record {
                current: Some(e),
                previous: None,
            },
        )
        .unwrap();
        let p = plan(tools.path());
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].id, "docker:img:1");
    }

    #[test]
    fn pdks_are_offered_only_when_present_and_removed_on_request() {
        let tools = tempfile::tempdir().unwrap();
        let pdks = tools.path().join("pdks");
        fs::create_dir_all(&pdks).unwrap();
        assert!(
            plan(tools.path()).is_empty(),
            "an empty folder is not offered"
        );
        fs::write(pdks.join("sky130A.txt"), "x").unwrap();
        assert!(plan(tools.path()).iter().any(|i| i.id == "pdks"));
        let runner = indie_exec::runner::FakeRunner::new(vec![]);
        let out = apply(&runner, tools.path(), &["pdks".into()]);
        assert!(out[0].ok, "{}", out[0].message);
        assert!(!pdks.exists());
    }
}
