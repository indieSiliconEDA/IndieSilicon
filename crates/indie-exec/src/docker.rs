//! Runs tools inside a Docker container (ADR-002).
//!
//! One `docker run --rm -i --init --name <unique> -v <project>:/work -w <cwd> <image> <prog> <args...>`
//! per invocation. Everything is an argument vector; no shell string is ever built.
//!
//! * The project root is bind-mounted at `/work`. Extra mounts (a PDK root, say) come from
//!   `[backends.docker]` and nothing else is visible. A host path outside every mount is
//!   refused with [`ExecError::OutsideMounts`] instead of being silently exposed.
//! * Only an explicit environment list reaches the container (`-e NAME=VALUE`).
//! * Killing the `docker` client does not stop the container, so each container gets a
//!   unique `--name` and cancel/timeout run `docker kill` + `docker rm -f` on it.
//! * The image must not define an `ENTRYPOINT` that swallows its arguments: the program
//!   is passed as the container command.
//!
//! Host paths are passed to `-v` in the host's native spelling (`F:\dir with space` on
//! Windows). Docker Desktop also accepts `/f/dir with space`, and `--mount` works too,
//! but `-v` with the native form needs no quoting for spaces or commas and is what we
//! tested (see docs/status/9A-docker-backend.md).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use indie_project::DockerSection;

use crate::process::{CancelToken, run_command};
use crate::{Backend, BackendKind, Cleanup, ExecError};

// There is deliberately no default image: `docker run` pulls a missing image, so a default
// name would run whatever sits behind it, with the project mounted. The image must be named
// by the user (`INDIE_DOCKER_IMAGE` or `[backends.docker] image`), pinned by tag or digest.
/// Environment variable that overrides the image (wins over indie.toml).
pub const IMAGE_ENV: &str = "INDIE_DOCKER_IMAGE";
/// Where the project root appears inside the container.
pub const WORK_DIR: &str = "/work";

const DAEMON_TIMEOUT: Duration = Duration::from_secs(12);
const IMAGE_TIMEOUT: Duration = Duration::from_secs(20);
const WHICH_TIMEOUT: Duration = Duration::from_secs(90);
const KILL_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a negative availability answer is trusted (a positive one is kept).
const NEGATIVE_TTL: Duration = Duration::from_secs(15);

/// How host paths are spelled. Tests use it to check Windows paths on any OS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathStyle {
    /// `C:\dir\file`, case-insensitive, `\` or `/` separators.
    Windows,
    /// `/dir/file`, case-sensitive.
    Posix,
}

impl PathStyle {
    pub fn host() -> Self {
        if cfg!(windows) {
            PathStyle::Windows
        } else {
            PathStyle::Posix
        }
    }

    fn case_insensitive(self) -> bool {
        self == PathStyle::Windows
    }
}

/// Splits an absolute path into normalised segments (`.`/`..` resolved lexically).
/// Windows paths start with the drive segment (`C:`). Returns `None` for relative paths,
/// UNC paths, drive-relative paths and paths that climb above the root.
fn host_segments(path: &str, style: PathStyle) -> Option<Vec<String>> {
    let mut segs = Vec::new();
    let (rest, floor) = match style {
        PathStyle::Windows => {
            let p = path.strip_prefix(r"\\?\").unwrap_or(path);
            let b = p.as_bytes();
            let drive_ok = b.len() >= 2
                && b[0].is_ascii_alphabetic()
                && b[1] == b':'
                && (b.len() == 2 || b[2] == b'\\' || b[2] == b'/');
            if !drive_ok {
                return None;
            }
            segs.push(p[..2].to_string());
            (&p[2..], 1)
        }
        PathStyle::Posix => {
            if !path.starts_with('/') {
                return None;
            }
            (path, 0)
        }
    };
    let sep: &[char] = if style == PathStyle::Windows {
        &['\\', '/']
    } else {
        &['/']
    };
    for part in rest.split(sep) {
        match part {
            "" | "." => {}
            ".." => {
                if segs.len() <= floor {
                    return None;
                }
                segs.pop();
            }
            s => segs.push(s.to_string()),
        }
    }
    Some(segs)
}

/// `rest` of `path` after `prefix`, if `prefix` is a leading run of segments.
fn strip_segments<'a>(
    path: &'a [String],
    prefix: &[String],
    case_insensitive: bool,
) -> Option<&'a [String]> {
    if path.len() < prefix.len() {
        return None;
    }
    let same = |a: &String, b: &String| {
        if case_insensitive {
            a.to_lowercase() == b.to_lowercase()
        } else {
            a == b
        }
    };
    path.iter()
        .zip(prefix)
        .all(|(a, b)| same(a, b))
        .then(|| &path[prefix.len()..])
}

/// One bind mount: a host directory visible at `container` inside the container.
#[derive(Debug, Clone)]
pub struct Mount {
    host: PathBuf,
    container: String,
    read_only: bool,
    host_segs: Vec<String>,
    container_segs: Vec<String>,
}

impl Mount {
    /// `host` must be an absolute directory path in `style`; `container` an absolute POSIX
    /// path other than `/`.
    pub fn new(
        host: impl Into<PathBuf>,
        container: &str,
        read_only: bool,
        style: PathStyle,
    ) -> Result<Self, String> {
        let host: PathBuf = host.into();
        let host_str = host.to_string_lossy().into_owned();
        let host_segs = host_segments(&host_str, style)
            .ok_or_else(|| format!("mount host path must be absolute: {host_str}"))?;
        if style == PathStyle::Posix && host_str.contains(':') {
            return Err(format!("mount host path may not contain ':': {host_str}"));
        }
        let container_segs = host_segments(container, PathStyle::Posix)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                format!("mount container path must be absolute and not '/': {container}")
            })?;
        if container.contains([':', ',']) {
            return Err(format!("mount container path is not allowed: {container}"));
        }
        let host = match host_str.strip_prefix(r"\\?\") {
            Some(plain) if style == PathStyle::Windows => PathBuf::from(plain),
            _ => host,
        };
        Ok(Self {
            host,
            container: format!("/{}", container_segs.join("/")),
            read_only,
            host_segs,
            container_segs,
        })
    }

    pub fn host(&self) -> &Path {
        &self.host
    }

    pub fn container(&self) -> &str {
        &self.container
    }

    pub fn read_only(&self) -> bool {
        self.read_only
    }

    fn volume_arg(&self) -> String {
        let ro = if self.read_only { ":ro" } else { "" };
        format!("{}:{}{ro}", self.host.to_string_lossy(), self.container)
    }
}

/// Settings for [`DockerBackend::from_config`].
#[derive(Debug, Clone, Default)]
pub struct DockerConfig {
    /// Image from indie.toml; `INDIE_DOCKER_IMAGE` still wins. With neither, Docker is unavailable.
    pub image: Option<String>,
    /// Host project root, mounted at `/work`. `None` means no project is mounted.
    pub project_root: Option<PathBuf>,
    /// `(host, container, read_only)`. A relative host path is relative to the project root.
    pub mounts: Vec<(PathBuf, String, bool)>,
    /// The only environment variables passed to the container.
    pub env: BTreeMap<String, String>,
}

impl DockerConfig {
    /// Builds a config from the `[backends.docker]` table of the project at `project_root`.
    pub fn from_section(section: Option<&DockerSection>, project_root: &Path) -> Self {
        let mut cfg = DockerConfig {
            project_root: Some(project_root.to_path_buf()),
            ..Default::default()
        };
        if let Some(s) = section {
            cfg.image = s.image.clone();
            cfg.env = s.env.clone();
            cfg.mounts = s
                .mounts
                .iter()
                .map(|m| (PathBuf::from(&m.host), m.container.clone(), m.read_only))
                .collect();
        }
        cfg
    }

    /// Finds the project containing the current directory (if any) and uses its
    /// `[backends.docker]` table. Used by `Toolchain::detect`, which isn't told the project.
    pub fn discover() -> Self {
        let Ok(cwd) = std::env::current_dir() else {
            return Self::default();
        };
        match indie_project::Project::discover(&cwd) {
            Ok(p) => Self::from_section(p.manifest.backends.docker.as_ref(), p.root()),
            Err(_) => Self::default(),
        }
    }
}

/// The image to use: `INDIE_DOCKER_IMAGE`, else `configured`, else empty (no default).
pub fn resolve_image(configured: Option<&str>) -> String {
    let from_env = std::env::var(IMAGE_ENV).ok();
    pick_image(from_env.as_deref(), configured)
}

fn pick_image(env: Option<&str>, configured: Option<&str>) -> String {
    [env, configured]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or("")
        .to_string()
}

fn valid_image_name(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | ':' | '.' | '_' | '-' | '@'))
}

fn valid_env_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[derive(Debug)]
pub struct DockerBackend {
    image: String,
    mounts: Vec<Mount>,
    env: Vec<(String, String)>,
    user: Option<String>,
    style: PathStyle,
    name_prefix: String,
    docker_bin: String,
    config_errors: Vec<String>,
    /// Daemon + image check: `Ok` is kept, `Err` is retried after [`NEGATIVE_TTL`].
    probe: Mutex<Option<(Result<(), String>, Instant)>>,
    which_cache: Mutex<HashMap<String, Option<String>>>,
}

impl DockerBackend {
    /// A backend with explicit mounts. The first mount is conventionally the project at `/work`.
    pub fn new(image: impl Into<String>, mounts: Vec<Mount>) -> Self {
        Self {
            image: image.into(),
            mounts,
            env: Vec::new(),
            user: None,
            style: PathStyle::host(),
            name_prefix: "indie".into(),
            docker_bin: "docker".into(),
            config_errors: Vec::new(),
            probe: Mutex::new(None),
            which_cache: Mutex::new(HashMap::new()),
        }
    }

    /// Detects settings from the environment and the project (see [`DockerConfig::discover`]).
    pub fn detect() -> Self {
        Self::from_config(DockerConfig::discover())
    }

    /// Never fails: a bad setting is remembered and makes the backend report unavailable
    /// with the reason (see [`Backend::unavailable_reason`]).
    pub fn from_config(cfg: DockerConfig) -> Self {
        let mut be = Self::new(resolve_image(cfg.image.as_deref()), Vec::new());
        if be.image.is_empty() {
            be.config_errors.push(
                "no engine image: set INDIE_DOCKER_IMAGE or `image` under [backends.docker] in                  indie.toml (pin a tag or digest; there is no default image)"
                    .into(),
            );
        } else if !valid_image_name(&be.image) {
            be.config_errors
                .push(format!("invalid docker image name '{}'", be.image));
        }
        let mut root_dir = None;
        if let Some(root) = &cfg.project_root {
            match dunce::canonicalize(root) {
                Ok(canon) if canon.is_dir() => {
                    match Mount::new(&canon, WORK_DIR, false, be.style) {
                        Ok(m) => be.mounts.push(m),
                        Err(e) => be.config_errors.push(e),
                    }
                    be.user = host_user(&canon);
                    root_dir = Some(canon);
                }
                _ => be.config_errors.push(format!(
                    "project root {} is not a directory",
                    root.display()
                )),
            }
        }
        for (host, container, read_only) in &cfg.mounts {
            let abs = match (&root_dir, host.is_absolute()) {
                (Some(root), false) => root.join(host),
                _ => host.clone(),
            };
            match dunce::canonicalize(&abs) {
                Ok(canon) if canon.is_dir() => {
                    if container == WORK_DIR || be.mounts.iter().any(|m| m.container == *container)
                    {
                        be.config_errors
                            .push(format!("container path {container} is mounted twice"));
                        continue;
                    }
                    match Mount::new(canon, container, *read_only, be.style) {
                        Ok(m) => be.mounts.push(m),
                        Err(e) => be.config_errors.push(e),
                    }
                }
                _ => be.config_errors.push(format!(
                    "docker mount host path {} is not a directory",
                    abs.display()
                )),
            }
        }
        for (k, v) in &cfg.env {
            if valid_env_name(k) {
                be.env.push((k.clone(), v.clone()));
            } else {
                be.config_errors
                    .push(format!("invalid environment variable name '{k}'"));
            }
        }
        be
    }

    pub fn image(&self) -> &str {
        &self.image
    }

    pub fn mounts(&self) -> &[Mount] {
        &self.mounts
    }

    /// Runs the container as `uid:gid` (set automatically on Linux hosts).
    pub fn with_user(mut self, user: Option<String>) -> Self {
        self.user = user;
        self
    }

    pub fn with_env(mut self, env: Vec<(String, String)>) -> Self {
        self.env = env;
        self
    }

    pub fn with_host_style(mut self, style: PathStyle) -> Self {
        self.style = style;
        self
    }

    /// Container names are `<prefix>-<random>`; tests use a unique prefix to find their own.
    pub fn with_name_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.name_prefix = prefix.into();
        self
    }

    /// Replaces the `docker` executable (tests use a missing one to check the fast failure).
    pub fn with_docker_bin(mut self, bin: impl Into<String>) -> Self {
        self.docker_bin = bin.into();
        self
    }

    pub fn name_prefix(&self) -> &str {
        &self.name_prefix
    }

    fn unique_name(&self) -> String {
        use std::hash::{BuildHasher, Hasher, RandomState};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let mut h = RandomState::new().build_hasher();
        h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
        h.write_u32(std::process::id());
        let a = h.finish();
        let b = RandomState::new().build_hasher().finish();
        format!("{}-{a:016x}{b:016x}", self.name_prefix)
    }

    /// The arguments after `docker`, for a container called `name`.
    pub fn run_args(&self, name: &str, program: &str, args: &[String], cwd: &str) -> Vec<String> {
        let mut v: Vec<String> = ["run", "--rm", "-i", "--init", "--name", name]
            .iter()
            .map(|s| s.to_string())
            .collect();
        if let Some(user) = &self.user {
            v.extend(["--user".into(), user.clone()]);
            // A numeric uid has no passwd entry or home directory in the image.
            v.extend(["-e".into(), "HOME=/tmp".into()]);
        }
        for m in &self.mounts {
            v.extend(["-v".into(), m.volume_arg()]);
        }
        for (k, val) in &self.env {
            v.extend(["-e".into(), format!("{k}={val}")]);
        }
        v.extend(["-w".into(), cwd.to_string(), self.image.clone()]);
        v.push(program.to_string());
        v.extend(args.iter().cloned());
        v
    }

    fn docker(&self, args: &[&str], timeout: Duration) -> Option<crate::process::Output> {
        let mut cmd = Command::new(&self.docker_bin);
        cmd.args(args);
        run_command(cmd, Some(timeout), &CancelToken::new(), &|_, _| {}, &|_| {
            true
        })
        .ok()
    }

    /// Checks config, daemon and image (cached). `Err` carries a user-facing reason.
    fn check(&self) -> Result<(), String> {
        let mut slot = self.probe.lock().unwrap();
        if let Some((res, at)) = slot.as_ref()
            && (res.is_ok() || at.elapsed() < NEGATIVE_TTL)
        {
            return res.clone();
        }
        let res = self.check_uncached();
        *slot = Some((res.clone(), Instant::now()));
        res
    }

    fn check_uncached(&self) -> Result<(), String> {
        if !self.config_errors.is_empty() {
            return Err(self.config_errors.join("; "));
        }
        let version = self.docker(
            &["version", "--format", "{{.Server.Version}}"],
            DAEMON_TIMEOUT,
        );
        match version {
            None => return Err("docker is not installed (no `docker` executable)".into()),
            Some(o) if o.timed_out => {
                return Err("docker did not answer in time (is Docker Desktop starting?)".into());
            }
            Some(o) if !o.success() => {
                return Err("docker daemon is not reachable (is Docker running?)".into());
            }
            Some(_) => {}
        }
        let image = self.docker(
            &["image", "inspect", "--format", "{{.Id}}", &self.image],
            IMAGE_TIMEOUT,
        );
        match image {
            Some(o) if o.success() => Ok(()),
            _ => Err(format!(
                "image {} is not present locally (run `docker pull {}` or set {IMAGE_ENV})",
                self.image, self.image
            )),
        }
    }

    fn translate(&self, host: &Path) -> Result<String, ExecError> {
        let s = host.to_string_lossy();
        if let Some(segs) = host_segments(&s, self.style)
            && let Some(p) = self.map_segments(&segs)
        {
            return Ok(p);
        }
        // Retry once with symlinks/short names resolved (the path must exist).
        if host.is_absolute()
            && let Ok(canon) = dunce::canonicalize(host)
            && let Some(segs) = host_segments(&canon.to_string_lossy(), self.style)
            && let Some(p) = self.map_segments(&segs)
        {
            return Ok(p);
        }
        Err(ExecError::OutsideMounts {
            path: host.to_path_buf(),
            backend: self.label(),
            mounted: self
                .mounts
                .iter()
                .map(|m| m.host.display().to_string())
                .collect::<Vec<_>>()
                .join(", "),
        })
    }

    fn map_segments(&self, segs: &[String]) -> Option<String> {
        // Longest matching mount wins so nested mounts shadow their parent.
        let (m, rest) = self
            .mounts
            .iter()
            .filter_map(|m| {
                strip_segments(segs, &m.host_segs, self.style.case_insensitive()).map(|r| (m, r))
            })
            .min_by_key(|(_, rest)| rest.len())?;
        let mut out = m.container.clone();
        for s in rest {
            out.push('/');
            out.push_str(s);
        }
        Some(out)
    }
}

/// Owner of the project root, so files written in the container belong to the host user.
/// Only Linux hosts need this (Docker Desktop maps ownership on macOS and Windows).
#[cfg(target_os = "linux")]
fn host_user(root: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let md = std::fs::metadata(root).ok()?;
    Some(format!("{}:{}", md.uid(), md.gid()))
}

#[cfg(not(target_os = "linux"))]
fn host_user(_root: &Path) -> Option<String> {
    None
}

/// Tools asked about in the first `which` container, so `indie doctor` starts one
/// container instead of one per tool (starting a container costs about a second).
/// Mirrors `indie_tools::TOOLS` plus tools later phases add; unlisted tools still work,
/// they just cost their own container.
const PREFETCH_TOOLS: &[&str] = &[
    "iverilog",
    "vvp",
    "verilator",
    "verilator_coverage",
    "yosys",
    "sby",
    "eqy",
    "openroad",
    "klayout",
    "magic",
    "netgen",
    "sta",
    "librelane",
    "python3",
    "slang",
    "slang-server",
    "verible-verilog-format",
    "surfer",
    "netlistsvg",
    "ciel",
    "gtkwave",
];

/// Maps each requested name to the absolute path `which` printed for it (matched by file
/// name), or `None` when it printed nothing for that name.
fn parse_which(stdout: &str, names: &[&str]) -> HashMap<String, Option<String>> {
    let mut found: HashMap<String, Option<String>> =
        names.iter().map(|n| (n.to_string(), None)).collect();
    for line in stdout.lines().map(str::trim).filter(|l| l.starts_with('/')) {
        if let Some(base) = line.rsplit('/').next()
            && let Some(slot @ None) = found.get_mut(base)
        {
            *slot = Some(line.to_string());
        }
    }
    found
}

fn is_plain_tool_name(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+'))
}

/// Kills and removes container `name`, retrying once in case it was still being created.
fn kill_container(docker_bin: &str, name: &str) {
    let run = |args: &[&str]| {
        let mut cmd = Command::new(docker_bin);
        cmd.args(args);
        run_command(
            cmd,
            Some(KILL_TIMEOUT),
            &CancelToken::new(),
            &|_, _| {},
            &|_| true,
        )
        .ok()
    };
    let filter = format!("name=^{name}$");
    for attempt in 0..3 {
        run(&["kill", name]);
        run(&["rm", "-f", name]);
        let still = run(&["ps", "-aq", "--filter", &filter]);
        if still.is_some_and(|o| o.success() && o.stdout.trim().is_empty()) {
            return;
        }
        if attempt < 2 {
            std::thread::sleep(Duration::from_millis(400));
        }
    }
}

impl Backend for DockerBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Docker
    }

    fn label(&self) -> String {
        format!("docker:{}", self.image)
    }

    /// True when `docker version` reaches the daemon and the image is present locally.
    /// Bounded by short timeouts; a missing Docker answers instantly.
    fn is_available(&self) -> bool {
        self.check().is_ok()
    }

    fn unavailable_reason(&self) -> Option<String> {
        self.check().err()
    }

    /// `docker run --rm <image> which <tool> ...`, cached per tool. The first lookup also
    /// asks for the other tools in [`PREFETCH_TOOLS`] in the same container, so a whole
    /// `indie doctor` costs one container start instead of one per tool. The image is
    /// never pulled here.
    fn which(&self, tool: &str) -> Option<String> {
        if !is_plain_tool_name(tool) || !self.is_available() {
            return None;
        }
        // Held across the container run so concurrent lookups wait for one answer.
        let mut cache = self.which_cache.lock().unwrap();
        if let Some(hit) = cache.get(tool) {
            return hit.clone();
        }
        let mut names: Vec<&str> = vec![tool];
        if cache.is_empty() {
            names.extend(PREFETCH_TOOLS.iter().filter(|t| **t != tool));
        }
        let name = self.unique_name();
        let mut cmd = Command::new(&self.docker_bin);
        cmd.args(["run", "--rm", "--pull", "never", "--name", &name])
            .arg(&self.image)
            .arg("which")
            .args(&names);
        let out = run_command(
            cmd,
            Some(WHICH_TIMEOUT),
            &CancelToken::new(),
            &|_, _| {},
            &|_| true,
        );
        let stdout = match out {
            // `which` exits 1 when any name is missing; stdout still lists the others.
            Ok(o) if o.timed_out => {
                kill_container(&self.docker_bin, &name);
                return None; // not cached: the next call may succeed
            }
            Ok(o) if matches!(o.exit_code, Some(0 | 1)) => o.stdout,
            _ => String::new(),
        };
        let found = parse_which(&stdout, &names);
        let answer = found.get(tool).cloned().flatten();
        cache.extend(found);
        answer
    }

    fn to_backend_path(&self, host: &Path) -> Result<String, ExecError> {
        self.translate(host)
    }

    /// A working directory outside every mount maps to `/`: nothing of the host is
    /// visible there, and path arguments are still refused individually.
    fn to_backend_cwd(&self, host: &Path) -> Result<String, ExecError> {
        Ok(self.translate(host).unwrap_or_else(|_| "/".into()))
    }

    fn to_host_path(&self, backend_path: &str) -> Option<PathBuf> {
        let segs = host_segments(backend_path, PathStyle::Posix)?;
        let (m, rest) = self
            .mounts
            .iter()
            .filter_map(|m| strip_segments(&segs, &m.container_segs, false).map(|r| (m, r)))
            .min_by_key(|(_, rest)| rest.len())?;
        let mut host = m.host.clone();
        host.extend(rest);
        Some(host)
    }

    fn command(&self, program: &str, args: &[String], cwd: &str) -> Command {
        let name = self.unique_name();
        let mut cmd = Command::new(&self.docker_bin);
        cmd.args(self.run_args(&name, program, args, cwd));
        cmd
    }

    fn kill_cleanup(&self, cmd: &Command) -> Option<Cleanup> {
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy()).collect();
        let name = args
            .iter()
            .position(|a| a == "--name")
            .and_then(|i| args.get(i + 1))?
            .to_string();
        let bin = self.docker_bin.clone();
        Some(Box::new(move || kill_container(&bin, &name)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win_backend() -> DockerBackend {
        DockerBackend::new(
            "img:1",
            vec![
                Mount::new(r"F:\My Projects\chip", WORK_DIR, false, PathStyle::Windows).unwrap(),
                Mount::new(r"D:\pdks", "/pdk", true, PathStyle::Windows).unwrap(),
                Mount::new(r"D:\pdks\sky130", "/pdk/sky", true, PathStyle::Windows).unwrap(),
            ],
        )
        .with_host_style(PathStyle::Windows)
    }

    fn posix_backend() -> DockerBackend {
        DockerBackend::new(
            "img:1",
            vec![Mount::new("/home/me/chip", WORK_DIR, false, PathStyle::Posix).unwrap()],
        )
        .with_host_style(PathStyle::Posix)
    }

    #[test]
    fn windows_paths_translate_both_ways() {
        let b = win_backend();
        let t = |p: &str| b.to_backend_path(Path::new(p)).unwrap();
        assert_eq!(t(r"F:\My Projects\chip"), "/work");
        assert_eq!(t(r"F:\My Projects\chip\rtl\a.v"), "/work/rtl/a.v");
        // Case-insensitive drive and directories, either separator, verbatim prefix.
        assert_eq!(t(r"f:\my projects\CHIP/rtl/a.v"), "/work/rtl/a.v");
        assert_eq!(t(r"\\?\F:\My Projects\chip\x"), "/work/x");
        assert_eq!(t(r"F:\My Projects\chip\rtl\..\tb\.\t.v"), "/work/tb/t.v");
        // Extra mounts; the nested, more specific mount wins.
        assert_eq!(t(r"D:\pdks\lib\a.lib"), "/pdk/lib/a.lib");
        assert_eq!(t(r"D:\pdks\sky130\x.lib"), "/pdk/sky/x.lib");
        assert_eq!(
            b.to_host_path("/work/rtl/a.v").unwrap(),
            PathBuf::from(r"F:\My Projects\chip")
                .join("rtl")
                .join("a.v")
        );
        assert_eq!(
            b.to_host_path("/pdk/sky/x.lib").unwrap(),
            PathBuf::from(r"D:\pdks\sky130").join("x.lib")
        );
        assert_eq!(
            b.to_host_path("/work").unwrap(),
            PathBuf::from(r"F:\My Projects\chip")
        );
        assert!(b.to_host_path("/usr/include/x.h").is_none());
        assert!(b.to_host_path("relative/x.v").is_none());
        // `..` can't climb out of the mount through the container side either.
        assert!(b.to_host_path("/work/../etc/passwd").is_none());
    }

    #[test]
    fn posix_paths_translate_and_are_case_sensitive() {
        let b = posix_backend();
        assert_eq!(
            b.to_backend_path(Path::new("/home/me/chip/rtl/a.v"))
                .unwrap(),
            "/work/rtl/a.v"
        );
        assert!(
            b.to_backend_path(Path::new("/home/me/CHIP/rtl/a.v"))
                .is_err()
        );
        assert_eq!(
            b.to_host_path("/work/rtl/a.v").unwrap(),
            PathBuf::from("/home/me/chip/rtl/a.v")
        );
    }

    #[test]
    fn paths_outside_the_mounts_are_refused() {
        let b = win_backend();
        for p in [
            r"F:\My Projects\other\x.v",
            r"F:\My Projects\chip\..\other\x.v", // `..` escape
            r"F:\My Projects\chipper\x.v",       // sibling sharing a name prefix
            r"C:\Windows\system.ini",
            r"\\server\share\x.v",
            r"rtl\a.v",   // relative
            r"F:rtl\a.v", // drive-relative
            r"F:\..\..\x",
        ] {
            let err = b.to_backend_path(Path::new(p)).unwrap_err();
            assert!(matches!(err, ExecError::OutsideMounts { .. }), "{p}: {err}");
        }
        let msg = b
            .to_backend_path(Path::new(r"C:\secret"))
            .unwrap_err()
            .to_string();
        assert!(
            msg.contains(r"C:\secret") && msg.contains("My Projects"),
            "{msg}"
        );
        assert!(
            posix_backend()
                .to_backend_path(Path::new("/home/me/chip/../.ssh/id"))
                .is_err()
        );
        // With no mounts nothing is reachable.
        let none = DockerBackend::new("img", vec![]).with_host_style(PathStyle::Posix);
        assert!(none.to_backend_path(Path::new("/tmp")).is_err());
    }

    #[test]
    fn cwd_outside_mounts_falls_back_to_root() {
        let b = win_backend();
        assert_eq!(
            b.to_backend_cwd(Path::new(r"F:\My Projects\chip\sub"))
                .unwrap(),
            "/work/sub"
        );
        assert_eq!(b.to_backend_cwd(Path::new(r"C:\Temp")).unwrap(), "/");
    }

    #[test]
    fn mount_validation() {
        let w = PathStyle::Windows;
        assert!(Mount::new("rel", "/x", true, w).is_err());
        assert!(Mount::new(r"C:\x", "relative", true, w).is_err());
        assert!(Mount::new(r"C:\x", "/", true, w).is_err());
        assert!(Mount::new(r"C:\x", "/a:b", true, w).is_err());
        assert!(Mount::new("/a:b", "/x", true, PathStyle::Posix).is_err());
        let m = Mount::new(r"\\?\C:\x y", "/x/../pdk/", true, w).unwrap();
        assert_eq!(m.container(), "/pdk");
        assert_eq!(m.host(), Path::new(r"C:\x y"));
        assert_eq!(m.volume_arg(), r"C:\x y:/pdk:ro");
    }

    #[test]
    fn run_args_are_an_argument_vector() {
        let b = win_backend().with_env(vec![("PDK_ROOT".into(), "/pdk".into())]);
        let args = b.run_args(
            "indie-abc",
            "/usr/bin/iverilog",
            &["-g2012".into(), "a b.v".into(), "; rm -rf /".into()],
            "/work/rtl",
        );
        assert_eq!(
            args,
            [
                "run",
                "--rm",
                "-i",
                "--init",
                "--name",
                "indie-abc",
                "-v",
                r"F:\My Projects\chip:/work",
                "-v",
                r"D:\pdks:/pdk:ro",
                "-v",
                r"D:\pdks\sky130:/pdk/sky:ro",
                "-e",
                "PDK_ROOT=/pdk",
                "-w",
                "/work/rtl",
                "img:1",
                "/usr/bin/iverilog",
                "-g2012",
                "a b.v",
                "; rm -rf /",
            ]
        );
    }

    #[test]
    fn user_is_passed_with_a_home() {
        let args = posix_backend()
            .with_user(Some("1000:1000".into()))
            .run_args("n", "x", &[], "/work");
        let i = args.iter().position(|a| a == "--user").unwrap();
        assert_eq!(args[i + 1], "1000:1000");
        assert!(args.windows(2).any(|w| w == ["-e", "HOME=/tmp"]));
        let none = posix_backend().run_args("n", "x", &[], "/work");
        assert!(!none.iter().any(|a| a == "--user" || a.starts_with("HOME=")));
        // No host environment is forwarded implicitly.
        assert!(!none.iter().any(|a| a == "-e"));
    }

    #[test]
    fn command_has_unique_container_names_and_a_kill_hook() {
        let b = posix_backend().with_name_prefix("indie-test");
        let c1 = b.command("x", &[], "/work");
        let c2 = b.command("x", &[], "/work");
        let name = |c: &Command| {
            let a: Vec<_> = c
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            a[a.iter().position(|x| x == "--name").unwrap() + 1].clone()
        };
        assert!(name(&c1).starts_with("indie-test-"));
        assert_ne!(name(&c1), name(&c2));
        assert!(b.kill_cleanup(&c1).is_some());
        assert!(b.kill_cleanup(&Command::new("echo")).is_none());
    }

    #[test]
    fn image_resolution_order() {
        assert_eq!(pick_image(Some("env:1"), Some("cfg:1")), "env:1");
        assert_eq!(pick_image(None, Some("cfg:1")), "cfg:1");
        assert_eq!(pick_image(Some("  "), Some("cfg:1")), "cfg:1");
        assert_eq!(pick_image(None, None), "");
        assert!(valid_image_name("ghcr.io/a/b:1.0"));
        assert!(valid_image_name("a@sha256:abcd"));
        assert!(!valid_image_name("-v"));
        assert!(!valid_image_name("a b"));
        assert!(!valid_image_name(""));
    }

    #[test]
    fn no_image_means_docker_is_unavailable_with_a_reason() {
        // `from_config` reads INDIE_DOCKER_IMAGE; only test the pure parts here.
        let mut be = DockerBackend::new("", Vec::new());
        assert!(be.image.is_empty());
        be.config_errors
            .push("no engine image: set INDIE_DOCKER_IMAGE".into());
        assert!(be.unavailable_reason().unwrap().contains("no engine image"));
    }

    #[test]
    fn which_output_is_matched_by_file_name() {
        let out = "/usr/bin/iverilog\n/usr/local/bin/yosys\nwarning: noise\n/usr/bin/other\n";
        let m = parse_which(out, &["iverilog", "yosys", "openroad"]);
        assert_eq!(m["iverilog"].as_deref(), Some("/usr/bin/iverilog"));
        assert_eq!(m["yosys"].as_deref(), Some("/usr/local/bin/yosys"));
        assert_eq!(m["openroad"], None);
        assert_eq!(m.len(), 3);
    }

    #[test]
    fn plain_tool_names_only() {
        assert!(is_plain_tool_name("openroad"));
        assert!(!is_plain_tool_name("-v"));
        assert!(!is_plain_tool_name("a b"));
        assert!(!is_plain_tool_name(""));
    }

    #[test]
    fn from_config_mounts_project_and_extras() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("pdk")).unwrap();
        let cfg = DockerConfig {
            image: Some("cfg:1".into()),
            project_root: Some(tmp.path().to_path_buf()),
            mounts: vec![
                ("pdk".into(), "/pdk".into(), true), // relative to the project
                ("nope".into(), "/nope".into(), true),
                ("pdk".into(), "/work".into(), true),
            ],
            env: [
                ("GOOD".to_string(), "1".to_string()),
                ("bad name".into(), "x".into()),
            ]
            .into(),
        };
        let b = DockerBackend::from_config(cfg);
        assert_eq!(b.mounts().len(), 2);
        assert_eq!(b.mounts()[0].container(), "/work");
        assert!(!b.mounts()[0].read_only());
        assert!(b.mounts()[1].read_only());
        assert_eq!(b.config_errors.len(), 3, "{:?}", b.config_errors);
        let reason = b.unavailable_reason().unwrap();
        assert!(
            reason.contains("nope") && reason.contains("bad name"),
            "{reason}"
        );
        assert!(!b.is_available());
        let p = b.mounts()[0].host().join("rtl").join("a.v");
        assert_eq!(b.to_backend_path(&p).unwrap(), "/work/rtl/a.v");
    }

    #[test]
    fn missing_docker_is_unavailable_immediately() {
        let b = posix_backend().with_docker_bin("indie-no-such-docker-binary");
        let start = Instant::now();
        assert!(!b.is_available());
        assert!(b.which("iverilog").is_none());
        assert!(b.unavailable_reason().unwrap().contains("not installed"));
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}
