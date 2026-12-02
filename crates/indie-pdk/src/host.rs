//! Where PDK commands run: a Linux backend (native Linux, a WSL distro, or the engine
//! container) reached through `indie-exec`. Nothing here builds a shell string; every command
//! is an argument vector (CLAUDE.md rule 2).

use std::collections::HashMap;
use std::fmt::Debug;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use indie_exec::{
    Arg, Backend, BackendKind, CancelToken, DockerBackend, DockerConfig, LineSink, Output,
    ResolvedTool, Toolchain,
};

use crate::PdkError;

/// Where the Docker backend sees the PDK store (ADR-012 creates this mount point).
pub const DOCKER_STORE: &str = "/pdks";
/// The PDK store inside a WSL distro or on a Linux host, relative to `$HOME`.
pub const HOME_STORE: &str = ".local/share/indie/pdk";
/// Overrides the store (an absolute Linux path as the backend sees it).
pub const STORE_ENV: &str = "INDIE_PDK_STORE";
/// Overrides the host directory mounted at `/pdks` for the Docker backend.
pub const DOCKER_DIR_ENV: &str = "INDIE_PDK_DIR";

/// How a command is run.
pub struct RunOpts<'a> {
    pub timeout: Option<Duration>,
    pub cancel: &'a CancelToken,
    pub sink: LineSink<'a>,
}

/// A Linux environment that can run PDK commands.
pub trait LinuxHost: Send + Sync + Debug {
    fn label(&self) -> String;
    fn kind(&self) -> BackendKind;
    /// The PDK store as this host sees it (an absolute POSIX path).
    fn store_root(&self) -> Result<String, PdkError>;
    /// Where the host keeps the store on the machine running `indie`, when it is visible
    /// there (`None` for a Docker volume or a WSL ext4 path without a UNC mapping).
    fn host_dir(&self) -> Option<PathBuf> {
        None
    }
    /// The absolute path of `tool` on this host.
    fn which(&self, tool: &str) -> Option<String>;
    /// Runs `argv` (program first). All arguments are already POSIX paths and literals.
    fn run(&self, argv: &[String], opts: &RunOpts<'_>) -> Result<Output, PdkError>;
}

#[derive(Debug, Clone)]
enum StoreSource {
    Fixed(String),
    /// Relative to `$HOME` inside the backend (asked once with `printenv HOME`).
    UnderHome(&'static str),
}

/// A [`LinuxHost`] on top of an `indie-exec` backend.
#[derive(Debug)]
pub struct BackendHost {
    backend: Arc<dyn Backend>,
    source: StoreSource,
    store: OnceLock<String>,
    which_cache: Mutex<HashMap<String, Option<String>>>,
    host_dir: Option<PathBuf>,
}

impl BackendHost {
    fn new(backend: Arc<dyn Backend>, source: StoreSource, host_dir: Option<PathBuf>) -> Self {
        let source = match std::env::var(STORE_ENV) {
            Ok(p) if p.starts_with('/') && !p.trim().is_empty() => {
                StoreSource::Fixed(p.trim_end_matches('/').to_string())
            }
            _ => source,
        };
        Self {
            backend,
            source,
            store: OnceLock::new(),
            which_cache: Mutex::new(HashMap::new()),
            host_dir,
        }
    }

    /// A host on `backend` with an explicit store path (used by tests and by callers that
    /// know where the store is).
    pub fn with_store(backend: Arc<dyn Backend>, store: impl Into<String>) -> Self {
        let store = store.into();
        let host = Self {
            backend,
            source: StoreSource::Fixed(store.clone()),
            store: OnceLock::new(),
            which_cache: Mutex::new(HashMap::new()),
            host_dir: None,
        };
        let _ = host.store.set(store);
        host
    }

    fn run_plain(&self, program: &str, args: &[&str]) -> Result<Output, PdkError> {
        let tool = ResolvedTool {
            name: program.to_string(),
            program: program.to_string(),
            backend: self.backend.clone(),
        };
        let args: Vec<Arg> = args.iter().map(|a| Arg::from(*a)).collect();
        tool.run(
            &args,
            &std::env::temp_dir(),
            Some(Duration::from_secs(60)),
            &CancelToken::new(),
            &|_, _| {},
        )
        .map_err(PdkError::Exec)
    }
}

impl LinuxHost for BackendHost {
    fn label(&self) -> String {
        self.backend.label()
    }

    fn kind(&self) -> BackendKind {
        self.backend.kind()
    }

    fn store_root(&self) -> Result<String, PdkError> {
        if let Some(s) = self.store.get() {
            return Ok(s.clone());
        }
        let root = match &self.source {
            StoreSource::Fixed(p) => p.clone(),
            StoreSource::UnderHome(rel) => {
                let out = self.run_plain("printenv", &["HOME"])?;
                let home = out.stdout.trim().trim_end_matches('/');
                if !out.success() || !home.starts_with('/') {
                    return Err(PdkError::HostCommand {
                        what: "reading $HOME".into(),
                        detail: format!("{}: printenv HOME gave '{}'", self.label(), out.stdout),
                    });
                }
                format!("{home}/{rel}")
            }
        };
        Ok(self.store.get_or_init(|| root).clone())
    }

    fn host_dir(&self) -> Option<PathBuf> {
        self.host_dir.clone()
    }

    fn which(&self, tool: &str) -> Option<String> {
        if let Some(hit) = self.which_cache.lock().unwrap().get(tool) {
            return hit.clone();
        }
        let found = self.backend.which(tool);
        self.which_cache
            .lock()
            .unwrap()
            .insert(tool.to_string(), found.clone());
        found
    }

    fn run(&self, argv: &[String], opts: &RunOpts<'_>) -> Result<Output, PdkError> {
        let (program, rest) = argv.split_first().ok_or_else(|| PdkError::HostCommand {
            what: "running a command".into(),
            detail: "empty argument vector".into(),
        })?;
        let tool = ResolvedTool {
            name: program.clone(),
            program: program.clone(),
            backend: self.backend.clone(),
        };
        let args: Vec<Arg> = rest.iter().cloned().map(Arg::from).collect();
        tool.run(
            &args,
            &std::env::temp_dir(),
            opts.timeout,
            opts.cancel,
            opts.sink,
        )
        .map_err(PdkError::Exec)
    }
}

/// Which Linux backend to use and where to put the store.
#[derive(Debug, Clone, Default)]
pub struct OpenOptions {
    /// Restrict the choice to one backend. Default: native Linux, then WSL, then Docker.
    pub backend: Option<BackendKind>,
    /// Host directory mounted at `/pdks` for Docker (default: `<tools dir>/pdks`,
    /// `INDIE_PDK_DIR` overrides).
    pub docker_dir: Option<PathBuf>,
}

/// Picks the Linux backend for PDK work. Native Windows and macOS are not Linux, so on
/// those hosts the choice is WSL or Docker.
pub fn open_host(
    toolchain: &Toolchain,
    opts: &OpenOptions,
) -> Result<Arc<dyn LinuxHost>, PdkError> {
    let want = |k: BackendKind| opts.backend.is_none_or(|w| w == k);
    let mut reasons: Vec<String> = Vec::new();
    for b in toolchain.backends() {
        match b.kind() {
            BackendKind::Native => {
                if want(BackendKind::Native) {
                    if cfg!(target_os = "linux") && b.is_available() {
                        return Ok(Arc::new(BackendHost::new(
                            b,
                            StoreSource::UnderHome(HOME_STORE),
                            None,
                        )));
                    }
                    reasons.push("native: not a Linux host".into());
                }
            }
            BackendKind::Wsl => {
                if want(BackendKind::Wsl) {
                    if b.is_available() {
                        return Ok(Arc::new(BackendHost::new(
                            b,
                            StoreSource::UnderHome(HOME_STORE),
                            None,
                        )));
                    }
                    reasons.push("wsl: no usable distro".into());
                }
            }
            BackendKind::Docker => {
                if want(BackendKind::Docker) {
                    match docker_host(opts) {
                        Ok(h) => return Ok(h),
                        Err(why) => reasons.push(format!("docker: {why}")),
                    }
                }
            }
        }
    }
    Err(PdkError::NoLinuxBackend(if reasons.is_empty() {
        "no backend matches the request".into()
    } else {
        reasons.join("; ")
    }))
}

/// The engine container with the PDK store mounted at `/pdks`. A named volume would be better
/// on Docker Desktop (bind mounts of Windows folders have no real symlinks), but the Docker
/// backend only mounts host directories; `verify_store` refuses a store on such a mount.
/// The host folder of the Docker PDK store: `INDIE_PDK_DIR`, else `<tools dir>/pdks`.
pub fn docker_store_dir() -> Option<PathBuf> {
    std::env::var_os(DOCKER_DIR_ENV)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| indie_exec::native::default_tools_dir().map(|d| d.join("pdks")))
}

fn docker_host(opts: &OpenOptions) -> Result<Arc<dyn LinuxHost>, String> {
    let mut cfg = DockerConfig::discover();
    let user_mounted = cfg.mounts.iter().any(|(_, c, _)| c == DOCKER_STORE);
    let mut host_dir = None;
    if !user_mounted {
        let dir = opts
            .docker_dir
            .clone()
            .or_else(docker_store_dir)
            .ok_or("cannot find a directory for the PDK store; set INDIE_PDK_DIR")?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
        cfg.mounts
            .push((dir.clone(), DOCKER_STORE.to_string(), false));
        host_dir = Some(dir);
    }
    let backend = DockerBackend::from_config(cfg);
    if !backend.is_available() {
        return Err(backend
            .unavailable_reason()
            .unwrap_or_else(|| "not available".into()));
    }
    Ok(Arc::new(BackendHost::new(
        Arc::new(backend),
        StoreSource::Fixed(DOCKER_STORE.to_string()),
        host_dir,
    )))
}
