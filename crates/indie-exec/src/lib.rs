//! Execution backends (ADR-002). A tool is resolved to a backend (native, WSL, later
//! Docker/SSH); invocations use argument vectors with explicit path arguments so each
//! backend can translate host paths. Nothing here ever builds a shell string.

pub mod docker;
pub mod native;
pub mod process;
pub mod runner;
pub mod wsl;

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub use docker::{DockerBackend, DockerConfig};
use indie_project::BackendChoice;
pub use native::NativeBackend;
pub use process::{CancelToken, LineSink, Output, Stream};
use serde::Serialize;
pub use wsl::WslBackend;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BackendKind {
    Native,
    Wsl,
    Docker,
}

impl fmt::Display for BackendKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            BackendKind::Native => "native",
            BackendKind::Wsl => "wsl",
            BackendKind::Docker => "docker",
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ExecError {
    #[error("failed to start {program}: {source}")]
    Spawn {
        program: String,
        source: std::io::Error,
    },
    #[error("cannot translate {path} for backend {backend}")]
    PathTranslation { path: PathBuf, backend: String },
    #[error("{tool} not found (looked in: {tried}). Run `indie doctor` for details.")]
    ToolNotFound { tool: String, tried: String },
    #[error(
        "{path} is outside everything backend {backend} can see (mounted: {})",
        if .mounted.is_empty() { "nothing" } else { .mounted }
    )]
    OutsideMounts {
        path: PathBuf,
        backend: String,
        mounted: String,
    },
    #[error("backend '{0}' is not available on this machine")]
    BackendUnavailable(String),
    #[error("backend '{backend}' is not usable: {reason}")]
    BackendUnusable { backend: String, reason: String },
    #[error("backend '{0}' is not implemented yet")]
    BackendNotImplemented(String),
}

/// Runs after a cancelled or timed-out invocation to stop what killing the client
/// process left behind (e.g. a Docker container).
pub type Cleanup = Box<dyn FnOnce() + Send>;

/// An execution environment that can run tools.
pub trait Backend: Send + Sync + fmt::Debug {
    fn kind(&self) -> BackendKind;
    /// Human-readable label, e.g. `native` or `wsl:Ubuntu`.
    fn label(&self) -> String;
    fn is_available(&self) -> bool;
    /// Resolves a tool name to the program path inside this backend.
    fn which(&self, tool: &str) -> Option<String>;
    fn to_backend_path(&self, host: &Path) -> Result<String, ExecError>;
    fn to_host_path(&self, backend_path: &str) -> Option<PathBuf>;
    /// Why the backend can't be used right now, when it can't.
    fn unavailable_reason(&self) -> Option<String> {
        None
    }
    /// The working directory as the backend sees it. A backend that exposes only part of
    /// the host (Docker) may fall back to a neutral directory instead of failing.
    fn to_backend_cwd(&self, host: &Path) -> Result<String, ExecError> {
        self.to_backend_path(host)
    }
    /// Builds the host-side command. `cwd` and `args` are already backend paths.
    fn command(&self, program: &str, args: &[String], cwd: &str) -> Command;
    fn keep_stderr_line(&self, _line: &str) -> bool {
        true
    }
    /// Called with the command before it is spawned; the returned hook runs after the
    /// process was killed because of cancellation or a timeout.
    fn kill_cleanup(&self, _cmd: &Command) -> Option<Cleanup> {
        None
    }
}

/// One argument. `Path` arguments are host paths, translated by the backend.
#[derive(Debug, Clone)]
pub enum Arg {
    Lit(String),
    Path(PathBuf),
    /// A literal prefix glued to a path, e.g. `-I` + dir or `-o` + file.
    PrefixedPath(String, PathBuf),
}

impl From<&str> for Arg {
    fn from(s: &str) -> Self {
        Arg::Lit(s.to_string())
    }
}
impl From<String> for Arg {
    fn from(s: String) -> Self {
        Arg::Lit(s)
    }
}
impl From<&Path> for Arg {
    fn from(p: &Path) -> Self {
        Arg::Path(p.to_path_buf())
    }
}
impl From<PathBuf> for Arg {
    fn from(p: PathBuf) -> Self {
        Arg::Path(p)
    }
}

/// A tool resolved to a specific backend and program path.
#[derive(Debug, Clone)]
pub struct ResolvedTool {
    pub name: String,
    pub program: String,
    pub backend: Arc<dyn Backend>,
}

impl ResolvedTool {
    /// Arguments as they will be passed, after path translation. Used for logging.
    pub fn translate_args(&self, args: &[Arg]) -> Result<Vec<String>, ExecError> {
        args.iter()
            .map(|a| match a {
                Arg::Lit(s) => Ok(s.clone()),
                Arg::Path(p) => self.backend.to_backend_path(p),
                Arg::PrefixedPath(prefix, p) => {
                    Ok(format!("{prefix}{}", self.backend.to_backend_path(p)?))
                }
            })
            .collect()
    }

    pub fn run(
        &self,
        args: &[Arg],
        cwd: &Path,
        timeout: Option<Duration>,
        cancel: &CancelToken,
        sink: LineSink<'_>,
    ) -> Result<Output, ExecError> {
        let args = self.translate_args(args)?;
        let cwd = self.backend.to_backend_cwd(cwd)?;
        let cmd = self.backend.command(&self.program, &args, &cwd);
        let cleanup = self.backend.kill_cleanup(&cmd);
        let backend = self.backend.clone();
        let out = process::run_command(cmd, timeout, cancel, sink, &move |l| {
            backend.keep_stderr_line(l)
        })?;
        // Killing the client (e.g. `docker run`) can leave the real process running.
        if (out.cancelled || out.timed_out)
            && let Some(cleanup) = cleanup
        {
            cleanup();
        }
        Ok(out)
    }

    /// Maps a path printed by the tool back to a host path (identity for native).
    pub fn host_path(&self, tool_path: &str) -> PathBuf {
        self.backend
            .to_host_path(tool_path)
            .unwrap_or_else(|| PathBuf::from(tool_path))
    }
}

/// The set of backends plus per-tool preferences. Resolution results are cached.
#[derive(Debug)]
pub struct Toolchain {
    native: Arc<dyn Backend>,
    wsl: Option<Arc<dyn Backend>>,
    docker: Option<Arc<dyn Backend>>,
    prefs: BTreeMap<String, BackendChoice>,
    /// The project lives on a WSL distro's disk: `auto` resolves in that distro only (see [`Toolchain::detect_in`]).
    engine_only: bool,
    cache: Mutex<HashMap<String, Option<ResolvedTool>>>,
}

impl Toolchain {
    /// Detects the backends available on this machine. The Docker backend takes its image
    /// and mounts from `INDIE_DOCKER_IMAGE` and the `[backends.docker]` table of the project
    /// containing the current directory; use [`Toolchain::detect_with`] to pass them
    /// explicitly.
    pub fn detect(prefs: BTreeMap<String, BackendChoice>) -> Self {
        Self::detect_with(prefs, DockerConfig::discover())
    }

    /// Like [`Toolchain::detect`], with explicit Docker settings (project root, image, mounts).
    pub fn detect_with(prefs: BTreeMap<String, BackendChoice>, docker: DockerConfig) -> Self {
        Self::detect_in(prefs, docker, None)
    }

    /// Like [`Toolchain::detect_with`], for the project at `root`. The WSL distro is then the one the project is
    /// stored on, else the engine `indie setup` recorded (never a plain `Ubuntu` beside it). A project on a
    /// distro's disk (`\\wsl.localhost\<distro>\...`) runs every `auto` tool in that distro: the Windows tools
    /// cannot read those paths, so `[backends]` needs no entry for it. An explicit `[backends]` choice still wins.
    pub fn detect_in(
        prefs: BTreeMap<String, BackendChoice>,
        docker: DockerConfig,
        root: Option<&Path>,
    ) -> Self {
        let wsl = WslBackend::detect_for(root);
        let wsl: Option<Arc<dyn Backend>> = if wsl.is_available() {
            Some(Arc::new(wsl))
        } else {
            None
        };
        let on_wsl_disk = root.is_some_and(|r| wsl::distro_of_path(&r.to_string_lossy()).is_some());
        // Always present so `indie doctor` can show it; whether the daemon is reachable
        // is only probed (with a timeout) when the backend is asked.
        let docker: Arc<dyn Backend> = Arc::new(DockerBackend::from_config(docker));
        let chain = Self::new(Arc::new(NativeBackend::from_env()), wsl, prefs).with_docker(docker);
        chain.project_on_wsl_disk(on_wsl_disk)
    }

    /// Marks the project as stored on a WSL distro's disk: `auto` then resolves in WSL only (when WSL exists).
    pub fn project_on_wsl_disk(mut self, on_disk: bool) -> Self {
        self.engine_only = on_disk && self.wsl.is_some();
        self
    }

    pub fn new(
        native: Arc<dyn Backend>,
        wsl: Option<Arc<dyn Backend>>,
        prefs: BTreeMap<String, BackendChoice>,
    ) -> Self {
        Self {
            native,
            wsl,
            docker: None,
            prefs,
            engine_only: false,
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// Adds the Docker backend, tried last by `auto`.
    pub fn with_docker(mut self, docker: Arc<dyn Backend>) -> Self {
        self.docker = Some(docker);
        self
    }

    /// Native, WSL (if present), Docker (if configured): the `auto` order. For a project on a WSL disk: WSL only.
    pub fn backends(&self) -> Vec<Arc<dyn Backend>> {
        if self.engine_only {
            return self.wsl.clone().into_iter().collect();
        }
        let mut v = vec![self.native.clone()];
        v.extend(self.wsl.clone());
        v.extend(self.docker.clone());
        v
    }

    pub fn preference(&self, tool: &str) -> BackendChoice {
        self.prefs.get(tool).copied().unwrap_or_default()
    }

    /// Resolves `tool` honouring `[backends]` in indie.toml. `auto` = native, then WSL.
    pub fn resolve(&self, tool: &str) -> Result<ResolvedTool, ExecError> {
        if let Some(hit) = self.cache.lock().unwrap().get(tool) {
            return hit.clone().ok_or_else(|| self.not_found(tool));
        }
        let candidates: Vec<Arc<dyn Backend>> = match self.preference(tool) {
            BackendChoice::Auto => self.backends(),
            BackendChoice::Native => vec![self.native.clone()],
            BackendChoice::Wsl => match &self.wsl {
                Some(w) => vec![w.clone()],
                None => return Err(ExecError::BackendUnavailable("wsl".into())),
            },
            BackendChoice::Docker => match &self.docker {
                Some(d) => match d.unavailable_reason() {
                    None => vec![d.clone()],
                    Some(reason) => {
                        return Err(ExecError::BackendUnusable {
                            backend: d.label(),
                            reason,
                        });
                    }
                },
                None => return Err(ExecError::BackendUnavailable("docker".into())),
            },
        };
        let found = candidates.into_iter().find_map(|b| {
            b.which(tool).map(|program| ResolvedTool {
                name: tool.to_string(),
                program,
                backend: b,
            })
        });
        self.cache
            .lock()
            .unwrap()
            .insert(tool.to_string(), found.clone());
        found.ok_or_else(|| self.not_found(tool))
    }

    fn not_found(&self, tool: &str) -> ExecError {
        let tried = match self.preference(tool) {
            BackendChoice::Auto => self
                .backends()
                .iter()
                .map(|b| b.label())
                .collect::<Vec<_>>()
                .join(", "),
            other => format!("{other:?}").to_lowercase(),
        };
        ExecError::ToolNotFound {
            tool: tool.to_string(),
            tried,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A backend that "has" a fixed set of tools, for resolution tests.
    #[derive(Debug)]
    struct FakeBackend {
        kind: BackendKind,
        tools: Vec<&'static str>,
    }

    impl Backend for FakeBackend {
        fn kind(&self) -> BackendKind {
            self.kind
        }
        fn label(&self) -> String {
            self.kind.to_string()
        }
        fn is_available(&self) -> bool {
            true
        }
        fn which(&self, tool: &str) -> Option<String> {
            self.tools
                .contains(&tool)
                .then(|| format!("/{}/{tool}", self.kind))
        }
        fn to_backend_path(&self, host: &Path) -> Result<String, ExecError> {
            Ok(host.to_string_lossy().into_owned())
        }
        fn to_host_path(&self, p: &str) -> Option<PathBuf> {
            Some(PathBuf::from(p))
        }
        fn command(&self, program: &str, args: &[String], _cwd: &str) -> Command {
            let mut c = Command::new(program);
            c.args(args);
            c
        }
    }

    fn chain(prefs: &[(&str, BackendChoice)]) -> Toolchain {
        Toolchain::new(
            Arc::new(FakeBackend {
                kind: BackendKind::Native,
                tools: vec!["iverilog", "vvp"],
            }),
            Some(Arc::new(FakeBackend {
                kind: BackendKind::Wsl,
                tools: vec!["iverilog", "verilator"],
            })),
            prefs.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        )
    }

    #[test]
    fn a_project_on_a_wsl_disk_resolves_every_auto_tool_in_the_engine() {
        // Native has iverilog and vvp, WSL has iverilog and verilator: with the project on the distro's disk the
        // Windows copy must not be chosen, whatever it can run.
        let tc = chain(&[]).project_on_wsl_disk(true);
        assert_eq!(
            tc.resolve("iverilog").unwrap().backend.kind(),
            BackendKind::Wsl
        );
        assert_eq!(
            tc.resolve("verilator").unwrap().backend.kind(),
            BackendKind::Wsl
        );
        // A tool only the Windows side has is not found, instead of failing later on a path it cannot read.
        assert!(matches!(
            tc.resolve("vvp"),
            Err(ExecError::ToolNotFound { .. })
        ));
        assert_eq!(tc.backends().len(), 1);
        // An explicit [backends] entry still wins.
        let pinned = chain(&[("vvp", BackendChoice::Native)]).project_on_wsl_disk(true);
        assert_eq!(
            pinned.resolve("vvp").unwrap().backend.kind(),
            BackendKind::Native
        );
        // Without WSL there is nothing to prefer, and a project on a Windows drive keeps the old order.
        let no_wsl = Toolchain::new(
            Arc::new(FakeBackend {
                kind: BackendKind::Native,
                tools: vec!["iverilog"],
            }),
            None,
            BTreeMap::new(),
        )
        .project_on_wsl_disk(true);
        assert_eq!(
            no_wsl.resolve("iverilog").unwrap().backend.kind(),
            BackendKind::Native
        );
        let drive = chain(&[]).project_on_wsl_disk(false);
        assert_eq!(
            drive.resolve("iverilog").unwrap().backend.kind(),
            BackendKind::Native
        );
    }

    #[test]
    fn auto_prefers_native_then_falls_back_to_wsl() {
        let tc = chain(&[]);
        assert_eq!(
            tc.resolve("iverilog").unwrap().backend.kind(),
            BackendKind::Native
        );
        assert_eq!(
            tc.resolve("verilator").unwrap().backend.kind(),
            BackendKind::Wsl
        );
        let err = tc.resolve("openroad").unwrap_err().to_string();
        assert!(err.contains("openroad not found"), "{err}");
    }

    #[test]
    fn explicit_preference_is_honoured() {
        let tc = chain(&[
            ("iverilog", BackendChoice::Wsl),
            ("verilator", BackendChoice::Native),
        ]);
        assert_eq!(
            tc.resolve("iverilog").unwrap().backend.kind(),
            BackendKind::Wsl
        );
        assert!(tc.resolve("verilator").is_err());
        assert!(matches!(
            chain(&[("x", BackendChoice::Docker)]).resolve("x"),
            Err(ExecError::BackendUnavailable(_))
        ));
    }

    fn chain_with_docker(prefs: &[(&str, BackendChoice)]) -> Toolchain {
        chain(prefs).with_docker(Arc::new(FakeBackend {
            kind: BackendKind::Docker,
            tools: vec!["iverilog", "verilator", "openroad"],
        }))
    }

    #[test]
    fn auto_tries_docker_last() {
        let tc = chain_with_docker(&[]);
        let kind = |t: &str| tc.resolve(t).unwrap().backend.kind();
        assert_eq!(kind("iverilog"), BackendKind::Native);
        assert_eq!(kind("verilator"), BackendKind::Wsl);
        assert_eq!(kind("openroad"), BackendKind::Docker);
        let err = tc.resolve("magic").unwrap_err().to_string();
        assert!(err.contains("native, wsl, docker"), "{err}");
        let kinds: Vec<_> = tc.backends().iter().map(|b| b.kind()).collect();
        assert_eq!(
            kinds,
            [BackendKind::Native, BackendKind::Wsl, BackendKind::Docker]
        );
    }

    #[test]
    fn docker_can_be_pinned() {
        let tc = chain_with_docker(&[("iverilog", BackendChoice::Docker)]);
        assert_eq!(
            tc.resolve("iverilog").unwrap().backend.kind(),
            BackendKind::Docker
        );
    }

    #[test]
    fn pinned_docker_reports_why_it_is_unusable() {
        let down = DockerBackend::new("img:1", vec![]).with_docker_bin("indie-no-such-docker");
        let tc = chain(&[("x", BackendChoice::Docker)]).with_docker(Arc::new(down));
        let err = tc.resolve("x").unwrap_err().to_string();
        assert!(
            err.contains("docker:img:1") && err.contains("not installed"),
            "{err}"
        );
    }

    #[test]
    fn prefixed_path_args_are_translated() {
        let tc = chain(&[]);
        let t = tc.resolve("iverilog").unwrap();
        let args = t
            .translate_args(&[
                Arg::from("-g2012"),
                Arg::PrefixedPath("-I".into(), "inc".into()),
            ])
            .unwrap();
        assert_eq!(args, vec!["-g2012", "-Iinc"]);
    }
}
