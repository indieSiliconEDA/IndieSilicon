//! List, install, verify and remove PDKs inside a Linux backend.
//!
//! Every action is a handful of argument vectors run through a [`LinuxHost`]: `ciel enable`
//! for the ciel-managed PDKs, and `git` plus all_free_pdks' own `install_pdks.py` (checked out
//! at its pinned commit) for the rest. We wrap those tools; we do not reimplement them
//! (CLAUDE.md rule 1). Installs are idempotent, so running one again after an interruption
//! resumes it.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use indie_exec::{CancelToken, Output, Stream, Toolchain};
use serde::Serialize;

use crate::PdkError;
use crate::catalog::{Catalog, InstallerKind, Pdk, PdkClass};
use crate::host::{LinuxHost, OpenOptions, RunOpts, open_host};
use crate::parse;
use crate::paths::{self, Inventory, PdkPaths};

/// Progress from a long operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum PdkEvent {
    /// A new phase started.
    Step { title: String },
    /// A line of output from an installer.
    Line { stream: String, text: String },
}

pub type EventSink<'a> = &'a (dyn Fn(&PdkEvent) + Sync);

/// How many times a failed `ciel enable` or `install_pdks.py` is retried (large downloads sometimes
/// time out or are reset; ciel removes what it had unpacked and install_pdks.py resumes, so retrying
/// is safe). Same number as all_free_pdks.
const CIEL_ATTEMPTS: u32 = 3;

/// A host without ciel (a plain WSL distro: often no pip, no ensurepip, no curl) gets a private,
/// pinned ciel in `<PDK_ROOT>/.indie-tools`, set up with the Python standard library and a pinned
/// pip wheel. Nothing system-wide changes. The ciel pin matches the engine image (engine/versions.lock).
const CIEL_PIN: &str = "ciel==3.3.0";
const PIP_WHEEL_URL: &str = "https://files.pythonhosted.org/packages/44/3c/d717024885424591d5376220b5e836c2d5293ce2011523c9de23ff7bf068/pip-25.3-py3-none-any.whl";
const PIP_WHEEL_SHA256: &str = "9655943313a94722b7774661c21049070f6bbb0a1516bf02f7c8d5d9201514cd";
/// Downloads a file with the Python standard library (no curl), checks its sha256 and moves it
/// into place. argv: <url> <sha256> <dest>
const FETCH_PY: &str = "import hashlib,os,sys,urllib.request as u;url,want,dest=sys.argv[1:4];b=u.urlopen(url,timeout=300).read();h=hashlib.sha256(b).hexdigest();h==want or sys.exit('the download does not match its checksum: '+h);os.makedirs(os.path.dirname(dest),exist_ok=True);open(dest+'.part','wb').write(b);os.replace(dest+'.part',dest)";

#[derive(Debug, Clone, Default)]
pub struct InstallOptions {
    /// Install only ciel's default libraries (no effect on PDKs without optional libraries).
    pub lean: bool,
    /// Don't check free disk space.
    pub skip_space_check: bool,
    /// Run the installer even when `verify` already passes.
    pub force: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct VerifyReport {
    pub pdk: String,
    pub ok: bool,
    pub checks: Vec<Check>,
    /// Optional libraries found in the tree beyond the lean set.
    pub extra_libraries: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstallReport {
    pub pdk: String,
    pub already_installed: bool,
    pub lean: bool,
    /// False when `lean` was asked for but this PDK has no optional libraries to leave out.
    pub lean_applied: bool,
    pub backend: String,
    pub pdk_root: String,
    pub elapsed_ms: u128,
    pub disk_kib: Option<u64>,
    pub verify: VerifyReport,
}

#[derive(Debug, Clone, Serialize)]
pub struct RemoveReport {
    pub pdk: String,
    pub removed: Vec<String>,
    /// The shared ORFS checkout was removed because no ORFS PDK was left.
    pub removed_shared: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PdkStatus {
    pub name: String,
    pub title: String,
    pub node: String,
    pub class: PdkClass,
    pub class_label: String,
    pub flow: String,
    pub manufacturable: bool,
    pub banner: Option<String>,
    pub size_gb: f64,
    /// `None` when no Linux backend is available to look.
    pub installed: Option<bool>,
}

/// What `indie doctor` shows about PDKs.
#[derive(Debug, Clone, Serialize)]
pub struct Doctor {
    pub backend: Option<String>,
    pub pdk_root: Option<String>,
    pub installed: Vec<String>,
    pub problem: Option<String>,
}

impl Doctor {
    pub fn lines(&self) -> Vec<String> {
        let mut v = Vec::new();
        match (&self.backend, &self.pdk_root) {
            (Some(b), Some(r)) => {
                v.push(format!("PDK store: {r} (in {b})"));
                if self.installed.is_empty() {
                    v.push("installed PDKs: none (indie pdk install <name>)".into());
                } else {
                    v.push(format!("installed PDKs: {}", self.installed.join(", ")));
                }
            }
            _ => v.push(format!(
                "PDKs: {}",
                self.problem.as_deref().unwrap_or("no Linux backend")
            )),
        }
        v
    }
}

struct Layout {
    store: String,
    afp: String,
    root: String,
}

impl Layout {
    fn new(store: String) -> Self {
        let store = store.trim_end_matches('/').to_string();
        let afp = format!("{store}/all_free_pdks");
        let root = format!("{afp}/pdks");
        Self { store, afp, root }
    }

    /// `rel` always comes from the validated catalogue (relative, no `..`).
    fn at(&self, rel: &str) -> String {
        debug_assert!(crate::catalog::safe_relative(rel), "{rel}");
        format!("{}/{rel}", self.root)
    }
}

pub struct PdkManager {
    host: Arc<dyn LinuxHost>,
    catalog: Catalog,
}

fn s(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

impl PdkManager {
    /// Picks the Linux backend from `toolchain` (see [`open_host`]).
    pub fn open(toolchain: &Toolchain, opts: &OpenOptions) -> Result<Self, PdkError> {
        Ok(Self::with_host(open_host(toolchain, opts)?))
    }

    pub fn with_host(host: Arc<dyn LinuxHost>) -> Self {
        Self {
            host,
            catalog: Catalog::embedded().clone(),
        }
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn backend_label(&self) -> String {
        self.host.label()
    }

    fn layout(&self) -> Result<Layout, PdkError> {
        Ok(Layout::new(self.host.store_root()?))
    }

    /// PDK_ROOT as the Linux backend sees it.
    pub fn pdk_root(&self) -> Result<String, PdkError> {
        Ok(self.layout()?.root)
    }

    /// The environment tools need to find the PDKs: pass it with [`paths::env_prefix`].
    pub fn env(&self) -> Result<Vec<(String, String)>, PdkError> {
        Ok(vec![("PDK_ROOT".into(), self.pdk_root()?)])
    }

    // ------------------------------------------------------------------ running commands

    fn run(
        &self,
        argv: Vec<String>,
        cancel: &CancelToken,
        sink: Option<EventSink<'_>>,
        timeout: Option<Duration>,
    ) -> Result<Output, PdkError> {
        let forward = |stream: Stream, line: &str| {
            if let Some(sink) = sink {
                sink(&PdkEvent::Line {
                    stream: match stream {
                        Stream::Stdout => "stdout",
                        Stream::Stderr => "stderr",
                    }
                    .into(),
                    text: line.to_string(),
                });
            }
        };
        let out = self.host.run(
            &argv,
            &RunOpts {
                timeout,
                cancel,
                sink: &forward,
            },
        )?;
        if out.cancelled {
            return Err(PdkError::Cancelled);
        }
        Ok(out)
    }

    /// A short query: no streaming, one minute at most.
    fn query(&self, argv: Vec<String>, cancel: &CancelToken) -> Result<Output, PdkError> {
        self.run(argv, cancel, None, Some(Duration::from_secs(60)))
    }

    fn require_ok(step: &str, out: &Output) -> Result<(), PdkError> {
        if out.success() {
            return Ok(());
        }
        let text = if out.stderr.trim().is_empty() {
            &out.stdout
        } else {
            &out.stderr
        };
        Err(PdkError::CommandFailed {
            step: step.to_string(),
            code: out.exit_code,
            tail: if out.timed_out {
                "timed out".into()
            } else {
                parse::tail_lines(text, 6)
            },
        })
    }

    /// Which of `rels` (relative to PDK_ROOT) exist, following a symlink at the end.
    fn existing(
        &self,
        lay: &Layout,
        rels: &[&str],
        cancel: &CancelToken,
    ) -> Result<HashSet<String>, PdkError> {
        let mut argv = s(&["find", "-H"]);
        argv.extend(rels.iter().map(|r| lay.at(r)));
        argv.extend(s(&["-maxdepth", "0", "-printf", "%p\\n"]));
        // A missing start point makes find exit non-zero but the rest is still listed.
        let out = self.query(argv, cancel)?;
        Ok(out
            .stdout
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect())
    }

    fn installed_set(
        &self,
        lay: &Layout,
        cancel: &CancelToken,
    ) -> Result<HashSet<String>, PdkError> {
        let mut argv = s(&["find", "-H"]);
        argv.push(lay.root.clone());
        argv.extend(s(&["-maxdepth", "1", "-mindepth", "1", "-printf", "%f\\n"]));
        let out = self.query(argv, cancel)?;
        Ok(out
            .stdout
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect())
    }

    // ------------------------------------------------------------------------- list, info

    /// The catalogue with install status.
    pub fn list(&self, cancel: &CancelToken) -> Result<Vec<PdkStatus>, PdkError> {
        let lay = self.layout()?;
        let present = self.installed_set(&lay, cancel)?;
        Ok(status_list(&self.catalog, Some(&present)))
    }

    /// Where PDKs would be, and which are there (for `indie doctor`).
    pub fn doctor(&self, cancel: &CancelToken) -> Doctor {
        let result = (|| {
            let lay = self.layout()?;
            let present = self.installed_set(&lay, cancel)?;
            let installed = self
                .catalog
                .pdks
                .iter()
                .filter(|p| present.contains(&p.probe))
                .map(|p| p.name.clone())
                .collect();
            Ok::<_, PdkError>((lay.root, installed))
        })();
        match result {
            Ok((root, installed)) => Doctor {
                backend: Some(self.host.label()),
                pdk_root: Some(root),
                installed,
                problem: None,
            },
            Err(e) => Doctor {
                backend: Some(self.host.label()),
                pdk_root: None,
                installed: Vec::new(),
                problem: Some(e.to_string()),
            },
        }
    }

    // ----------------------------------------------------------------------------- install

    pub fn install(
        &self,
        name: &str,
        opts: &InstallOptions,
        cancel: &CancelToken,
        sink: EventSink<'_>,
    ) -> Result<InstallReport, PdkError> {
        let pdk = self.catalog.find(name)?.clone();
        let started = Instant::now();
        let lay = self.layout()?;
        let step = |t: &str| sink(&PdkEvent::Step { title: t.into() });
        let lean_applied = opts.lean
            && pdk
                .ciel
                .as_ref()
                .is_some_and(|c| !c.extra_libraries.is_empty());

        step(&format!("Preparing the PDK store {}", lay.root));
        self.preflight(&lay, &pdk, opts, cancel)?;

        if !opts.force {
            let v = self.verify_in(&pdk, &lay, !opts.lean, cancel)?;
            if v.ok {
                return Ok(InstallReport {
                    pdk: pdk.name.clone(),
                    already_installed: true,
                    lean: opts.lean,
                    lean_applied,
                    backend: self.host.label(),
                    pdk_root: lay.root.clone(),
                    elapsed_ms: started.elapsed().as_millis(),
                    disk_kib: None,
                    verify: v,
                });
            }
        }

        match pdk.installer {
            InstallerKind::Ciel => self.install_ciel(&pdk, &lay, opts, cancel, sink)?,
            InstallerKind::Git => self.install_git(&pdk, &lay, cancel, sink)?,
        }

        step("Verifying");
        let verify = self.verify_in(&pdk, &lay, !opts.lean, cancel)?;
        if !verify.ok {
            let failed: Vec<String> = verify
                .checks
                .iter()
                .filter(|c| !c.ok)
                .map(|c| format!("{}: {}", c.name, c.detail))
                .collect();
            return Err(PdkError::CommandFailed {
                step: "verify after install".into(),
                code: None,
                tail: failed.join("; "),
            });
        }
        Ok(InstallReport {
            pdk: pdk.name.clone(),
            already_installed: false,
            lean: opts.lean,
            lean_applied,
            backend: self.host.label(),
            pdk_root: lay.root.clone(),
            elapsed_ms: started.elapsed().as_millis(),
            disk_kib: self.disk_usage(&pdk, &lay, cancel),
            verify,
        })
    }

    /// Creates the store, refuses file systems that break symlinks, checks space and tools.
    fn preflight(
        &self,
        lay: &Layout,
        pdk: &Pdk,
        opts: &InstallOptions,
        cancel: &CancelToken,
    ) -> Result<(), PdkError> {
        let out = self.query(s(&["mkdir", "-p", &lay.root]), cancel)?;
        Self::require_ok("creating the PDK store", &out)?;

        let mi = self.query(s(&["cat", "/proc/self/mountinfo"]), cancel)?;
        if mi.success() {
            let in_container = self.host.kind() == indie_exec::BackendKind::Docker;
            if let Some(m) = parse::mount_for(&mi.stdout, &lay.root) {
                parse::check_store_fs(&lay.store, &m, in_container).map_err(|reason| {
                    PdkError::UnsuitableStore {
                        path: lay.store.clone(),
                        reason,
                    }
                })?;
            }
        }

        if !opts.skip_space_check {
            let df = self.query(s(&["df", "-Pk", &lay.root]), cancel)?;
            if let Some(free_kib) = parse::df_available_kib(&df.stdout) {
                let free_gb = free_kib as f64 / 1_048_576.0;
                let need_gb = pdk.size_gb * 1.2;
                if free_gb < need_gb {
                    return Err(PdkError::InsufficientSpace {
                        path: lay.root.clone(),
                        need_gb,
                        free_gb,
                    });
                }
            }
        }

        // Without ciel, python3 is enough: `ciel_path` sets up a private ciel.
        let need: &[(&str, &str)] = match pdk.installer {
            InstallerKind::Ciel if self.host.which("ciel").is_some() => &[],
            InstallerKind::Ciel => &[(
                "python3",
                "ciel is not installed, and setting up a private copy needs Python 3. Install python3, or use the engine (Docker image), which ships ciel.",
            )],
            InstallerKind::Git => &[
                ("git", "Install git 2.25 or newer (sparse checkout)."),
                ("python3", "Install Python 3.10 or newer."),
            ],
        };
        for (tool, hint) in need {
            if self.host.which(tool).is_none() {
                return Err(PdkError::ToolMissing {
                    tool: (*tool).into(),
                    host: self.host.label(),
                    hint: (*hint).into(),
                });
            }
        }
        Ok(())
    }

    fn install_ciel(
        &self,
        pdk: &Pdk,
        lay: &Layout,
        opts: &InstallOptions,
        cancel: &CancelToken,
        sink: EventSink<'_>,
    ) -> Result<(), PdkError> {
        let spec = pdk
            .ciel
            .as_ref()
            .expect("validated: ciel PDKs have a [pdk.ciel] table");
        let ciel = self.ciel_path(lay, cancel, sink)?;
        let argv = ciel_enable_argv(&ciel, &lay.root, spec, opts.lean);
        for attempt in 1..=CIEL_ATTEMPTS {
            sink(&PdkEvent::Step {
                title: format!(
                    "ciel enable {} {}{}",
                    spec.family,
                    &spec.version[..12],
                    if attempt > 1 {
                        format!(" (attempt {attempt}/{CIEL_ATTEMPTS})")
                    } else {
                        String::new()
                    }
                ),
            });
            let out = self.run(argv.clone(), cancel, Some(sink), None)?;
            if out.success() {
                return Ok(());
            }
            if attempt == CIEL_ATTEMPTS {
                return Self::require_ok("ciel enable", &out);
            }
        }
        Ok(())
    }

    /// The host's ciel, or a private pinned one under `<PDK_ROOT>/.indie-tools` (set up once).
    fn ciel_path(
        &self,
        lay: &Layout,
        cancel: &CancelToken,
        sink: EventSink<'_>,
    ) -> Result<String, PdkError> {
        if let Some(c) = self.host.which("ciel") {
            return Ok(c);
        }
        let tools = format!("{}/.indie-tools", lay.root);
        let venv = format!("{tools}/ciel-venv");
        let ciel = format!("{venv}/bin/ciel");
        if self.query(s(&["test", "-x", &ciel]), cancel)?.success() {
            return Ok(ciel);
        }
        let python = self
            .host
            .which("python3")
            .ok_or_else(|| PdkError::ToolMissing {
                tool: "python3".into(),
                host: self.host.label(),
                hint: "Install python3, or use the engine (Docker image), which ships ciel.".into(),
            })?;
        sink(&PdkEvent::Step {
            title: format!("Setting up {CIEL_PIN} in the PDK folder (once)"),
        });
        let wheel = format!(
            "{tools}/{}",
            PIP_WHEEL_URL.rsplit('/').next().unwrap_or("pip.whl")
        );
        if !self.query(s(&["test", "-f", &wheel]), cancel)?.success() {
            let out = self.run(
                s(&[
                    &python,
                    "-c",
                    FETCH_PY,
                    PIP_WHEEL_URL,
                    PIP_WHEEL_SHA256,
                    &wheel,
                ]),
                cancel,
                Some(sink),
                Some(Duration::from_secs(600)),
            )?;
            Self::require_ok("downloading pip (to set up ciel)", &out)?;
        }
        let out = self.query(s(&[&python, "-m", "venv", "--without-pip", &venv]), cancel)?;
        Self::require_ok("creating the ciel environment", &out)?;
        // pip runs straight from its wheel; it installs ciel into the venv only.
        let out = self.run(
            s(&[
                &format!("{venv}/bin/python"),
                &format!("{wheel}/pip"),
                "install",
                "--quiet",
                "--disable-pip-version-check",
                CIEL_PIN,
            ]),
            cancel,
            Some(sink),
            Some(Duration::from_secs(900)),
        )?;
        Self::require_ok("installing ciel", &out)?;
        Ok(ciel)
    }

    fn install_git(
        &self,
        pdk: &Pdk,
        lay: &Layout,
        cancel: &CancelToken,
        sink: EventSink<'_>,
    ) -> Result<(), PdkError> {
        let git = self.host.which("git").unwrap_or_else(|| "git".into());
        let python = self
            .host
            .which("python3")
            .unwrap_or_else(|| "python3".into());
        let meta = &self.catalog.meta;
        sink(&PdkEvent::Step {
            title: format!(
                "Fetching all_free_pdks {}",
                &meta.all_free_pdks_commit[..12]
            ),
        });

        let has_repo = self
            .query(s(&["test", "-d", &format!("{}/.git", lay.afp)]), cancel)?
            .success();
        if !has_repo {
            let out = self.query(s(&["mkdir", "-p", &lay.afp]), cancel)?;
            Self::require_ok("creating the all_free_pdks directory", &out)?;
            let out = self.query(git_argv(&git, &lay.afp, &["init", "-q"]), cancel)?;
            Self::require_ok("git init", &out)?;
        }
        let remote = self.query(
            git_argv(&git, &lay.afp, &["remote", "get-url", "origin"]),
            cancel,
        )?;
        if !remote.success() {
            let out = self.query(
                git_argv(
                    &git,
                    &lay.afp,
                    &["remote", "add", "origin", &meta.all_free_pdks_repo],
                ),
                cancel,
            )?;
            Self::require_ok("git remote add", &out)?;
        }
        let head = self.query(git_argv(&git, &lay.afp, &["rev-parse", "HEAD"]), cancel)?;
        if !(head.success() && head.stdout.trim() == meta.all_free_pdks_commit) {
            let out = self.run(
                git_argv(
                    &git,
                    &lay.afp,
                    &[
                        "fetch",
                        "--depth",
                        "1",
                        "origin",
                        &meta.all_free_pdks_commit,
                    ],
                ),
                cancel,
                Some(sink),
                None,
            )?;
            Self::require_ok("git fetch all_free_pdks", &out)?;
            let out = self.query(
                git_argv(
                    &git,
                    &lay.afp,
                    &["checkout", "-q", "-f", "--detach", "FETCH_HEAD"],
                ),
                cancel,
            )?;
            Self::require_ok("git checkout all_free_pdks", &out)?;
        }

        // all_free_pdks pins ORFS 75ac7bc with patches made for it. The engine's OpenROAD is built
        // from meta.orfs_commit, whose scripts run unpatched (docs/status/6B-orfs.md), so its
        // pdks.json is pointed there before its installer runs.
        if pdk.requires.iter().any(|r| r == "orfs") {
            let manifest = format!("{}/pdks.json", lay.afp);
            let out = self.query(
                s(&[&python, "-c", REPIN_ORFS, &manifest, &meta.orfs_commit]),
                cancel,
            )?;
            Self::require_ok("pinning OpenROAD-flow-scripts for the engine", &out)?;
        }

        let script = format!("{}/install_pdks.py", lay.afp);
        let argv = s(&[
            &python,
            &script,
            "--only",
            &pdk.afp_name,
            "--skip-space-check",
        ]);
        // A dropped connection (for example "Connection reset by peer") fails the script; it
        // resumes where it stopped, so retrying is safe.
        for attempt in 1..=CIEL_ATTEMPTS {
            sink(&PdkEvent::Step {
                title: format!(
                    "install_pdks.py --only {}{}",
                    pdk.afp_name,
                    if attempt > 1 {
                        format!(" (attempt {attempt}/{CIEL_ATTEMPTS})")
                    } else {
                        String::new()
                    }
                ),
            });
            let out = self.run(argv.clone(), cancel, Some(sink), None)?;
            if out.success() || attempt == CIEL_ATTEMPTS {
                return Self::require_ok(
                    "install_pdks.py (run `indie pdk install` again to resume)",
                    &out,
                );
            }
        }
        Ok(())
    }

    fn disk_usage(&self, pdk: &Pdk, lay: &Layout, cancel: &CancelToken) -> Option<u64> {
        let rels: Vec<String> = match ciel_own_dir(pdk, &self.catalog) {
            Some(d) => vec![d],
            None => pdk.git_checks.iter().map(|g| g.dest.clone()).collect(),
        };
        let mut argv = s(&["du", "-sk", "--"]);
        argv.extend(rels.iter().map(|r| lay.at(r)));
        let out = self.query(argv, cancel).ok()?;
        let total: u64 = out
            .stdout
            .lines()
            .filter_map(|l| l.split_whitespace().next()?.parse::<u64>().ok())
            .sum();
        (total > 0).then_some(total)
    }

    // ----------------------------------------------------------------------------- verify

    /// Checks hashes and commits of an installed PDK, and that its files can be found.
    /// `full` also requires the optional libraries (the non-lean install).
    pub fn verify(
        &self,
        name: &str,
        full: bool,
        cancel: &CancelToken,
    ) -> Result<VerifyReport, PdkError> {
        let pdk = self.catalog.find(name)?.clone();
        let lay = self.layout()?;
        self.verify_in(&pdk, &lay, full, cancel)
    }

    fn verify_in(
        &self,
        pdk: &Pdk,
        lay: &Layout,
        full: bool,
        cancel: &CancelToken,
    ) -> Result<VerifyReport, PdkError> {
        let mut checks: Vec<Check> = Vec::new();
        let mut extra_libraries = Vec::new();
        let mut add = |name: &str, ok: bool, detail: String| {
            checks.push(Check {
                name: name.into(),
                ok,
                detail,
            })
        };
        let present = self.existing(lay, &[&pdk.probe], cancel)?;
        if !present.contains(&lay.at(&pdk.probe)) {
            add(
                "installed",
                false,
                format!("{} does not exist", lay.at(&pdk.probe)),
            );
            return Ok(report(pdk, checks, extra_libraries));
        }

        match (&pdk.ciel, pdk.installer) {
            (Some(spec), InstallerKind::Ciel) => {
                let vdir = format!("ciel/{}/versions/{}", spec.family, spec.version);
                let there = self.existing(lay, &[&vdir, &pdk.dir], cancel)?;
                add(
                    "pinned version",
                    there.contains(&lay.at(&vdir)),
                    format!("{} (open_pdks/upstream {})", lay.at(&vdir), spec.version),
                );
                let link = self.query(s(&["readlink", "-f", &lay.at(&pdk.dir)]), cancel)?;
                let target = link.stdout.trim().to_string();
                add(
                    "enabled version",
                    target.contains(&format!("/versions/{}/", spec.version)),
                    format!("{} -> {target}", pdk.dir),
                );
                let mut argv = s(&["find", "-H"]);
                argv.push(lay.at(&format!("{}/libs.ref", pdk.dir)));
                argv.extend(s(&["-mindepth", "1", "-maxdepth", "1", "-printf", "%f\\n"]));
                let out = self.query(argv, cancel)?;
                let have: HashSet<String> =
                    out.stdout.lines().map(|l| l.trim().to_string()).collect();
                let want = spec.libraries(!full);
                let missing: Vec<&String> = want.iter().filter(|l| !have.contains(*l)).collect();
                add(
                    "libraries",
                    missing.is_empty(),
                    if missing.is_empty() {
                        format!("{} present", want.len())
                    } else {
                        format!(
                            "missing {}",
                            missing
                                .iter()
                                .map(|m| m.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    },
                );
                extra_libraries = spec
                    .extra_libraries
                    .iter()
                    .filter(|l| have.contains(*l))
                    .cloned()
                    .collect();
            }
            _ => {
                let git = self.host.which("git").unwrap_or_else(|| "git".into());
                for g in &pdk.git_checks {
                    let out = self.query(
                        git_argv(&git, &lay.at(&g.dest), &["rev-parse", "HEAD"]),
                        cancel,
                    )?;
                    let head = out.stdout.trim().to_string();
                    add(
                        &format!("commit of {}", g.dest),
                        out.success() && head == g.commit,
                        if out.success() {
                            format!("{} (pinned {})", short(&head), short(&g.commit))
                        } else {
                            format!("{} is not a git checkout", lay.at(&g.dest))
                        },
                    );
                }
                if !pdk.assets.is_empty() {
                    let dir = lay.at(&format!(".cache/{}", pdk.afp_name));
                    let out = self.query(
                        s(&[
                            "grep",
                            "-r",
                            "-H",
                            "-I",
                            "--include=*.extracted",
                            "-e",
                            ".",
                            "--",
                            &dir,
                        ]),
                        cancel,
                    )?;
                    for a in &pdk.assets {
                        let marker = format!("{dir}/{}.extracted:{}", a.name, a.sha256);
                        add(
                            &format!("sha256 of {}", a.name),
                            out.stdout.lines().any(|l| l.trim() == marker),
                            format!("expected {}", short(&a.sha256)),
                        );
                    }
                }
                if !pdk.verify.must_exist.is_empty() {
                    let rels: Vec<&str> =
                        pdk.verify.must_exist.iter().map(String::as_str).collect();
                    let there = self.existing(lay, &rels, cancel)?;
                    for r in &rels {
                        add(
                            &format!("exists {r}"),
                            there.contains(&lay.at(r)),
                            lay.at(r),
                        );
                    }
                }
            }
        }

        // The files a flow needs must be discoverable (this is what the Wave 3 flows call).
        match self
            .inventory(pdk, lay, cancel)
            .and_then(|inv| paths::resolve(pdk, &lay.root, None, &inv))
        {
            Ok(p) => add(
                "standard cell files",
                true,
                format!(
                    "{}: {} liberty corner(s), {} LEF, tech LEF, {} GDS",
                    p.std_cell_lib,
                    p.liberty.len(),
                    p.lef.len(),
                    p.gds.len()
                ),
            ),
            Err(e) => add("standard cell files", false, e.to_string()),
        }
        Ok(report(pdk, checks, extra_libraries))
    }

    // ------------------------------------------------------------------------------ paths

    fn inventory(
        &self,
        pdk: &Pdk,
        lay: &Layout,
        cancel: &CancelToken,
    ) -> Result<Inventory, PdkError> {
        // Prune the tool-setup trees (libs.tech) and .git: no pattern looks there, and they hold
        // most of the files. `-H` follows the PDK directory itself when it is a symlink.
        let mut argv = s(&["find", "-H"]);
        argv.push(lay.at(&pdk.dir));
        argv.extend(s(&[
            "-maxdepth",
            "6",
            "(",
            "-name",
            "libs.tech",
            "-o",
            "-name",
            ".git",
            ")",
            "-prune",
            "-o",
            "!",
            "-type",
            "d",
            "-printf",
            "%P\\n",
        ]));
        let out = self.query(argv, cancel)?;
        Self::require_ok("listing the installed PDK", &out)?;
        Ok(Inventory::from_find_output(&out.stdout))
    }

    /// The files a flow should use for an installed PDK, found in the installed tree.
    /// `std_cell_lib` defaults to the catalogue's default library.
    pub fn paths(
        &self,
        name: &str,
        std_cell_lib: Option<&str>,
        cancel: &CancelToken,
    ) -> Result<PdkPaths, PdkError> {
        let pdk = self.catalog.find(name)?;
        let lay = self.layout()?;
        let there = self.existing(&lay, &[&pdk.probe], cancel)?;
        if !there.contains(&lay.at(&pdk.probe)) {
            return Err(PdkError::NotInstalled(pdk.name.clone()));
        }
        let inv = self.inventory(pdk, &lay, cancel)?;
        paths::resolve(pdk, &lay.root, std_cell_lib, &inv)
    }

    // ------------------------------------------------------------------------------ remove

    pub fn remove(&self, name: &str, cancel: &CancelToken) -> Result<RemoveReport, PdkError> {
        let pdk = self.catalog.find(name)?.clone();
        let lay = self.layout()?;
        let present = self.installed_set(&lay, cancel)?;
        if !present.contains(&pdk.probe) {
            return Err(PdkError::NotInstalled(pdk.name));
        }
        let rels = remove_paths(&pdk, &self.catalog);
        let mut argv = s(&["rm", "-rf", "--"]);
        argv.extend(rels.iter().map(|r| lay.at(r)));
        let out = self.query(argv, cancel)?;
        Self::require_ok("removing the PDK", &out)?;

        // The ORFS checkout is shared; drop it with the last PDK that needs it.
        let mut removed_shared = false;
        let still_needed = self.catalog.pdks.iter().any(|p| {
            p.name != pdk.name
                && p.requires.iter().any(|r| r == "orfs")
                && present.contains(&p.probe)
        });
        if pdk.requires.iter().any(|r| r == "orfs") && !still_needed {
            let out = self.query(s(&["rm", "-rf", "--", &lay.at("orfs")]), cancel)?;
            Self::require_ok("removing the shared ORFS checkout", &out)?;
            removed_shared = true;
        }
        Ok(RemoveReport {
            pdk: pdk.name,
            removed: rels,
            removed_shared,
        })
    }
}

/// `git -C <dir> -c advice.detachedHead=false <args>`.
/// `python3 -c REPIN_ORFS <pdks.json> <commit>`: sets all_free_pdks's ORFS commit, drops its patches.
const REPIN_ORFS: &str = "import json, sys
path, commit = sys.argv[1], sys.argv[2]
with open(path) as f:
    cfg = json.load(f)
orfs = cfg['pdks']['orfs']
orfs['commit'] = commit
orfs['patches'] = []
with open(path, 'w') as f:
    f.write(json.dumps(cfg, indent=2) + '\\n')
";

fn git_argv(git: &str, dir: &str, args: &[&str]) -> Vec<String> {
    let mut v = s(&[git, "-C", dir, "-c", "advice.detachedHead=false"]);
    v.extend(args.iter().map(|a| a.to_string()));
    v
}

/// `ciel enable` with the environment variables ciel reads (`PDK`, `PDK_FAMILY`, `PDK_ROOT`)
/// removed, so a stale shell setting can't redirect it, exactly as all_free_pdks does.
pub fn ciel_enable_argv(
    ciel: &str,
    pdk_root: &str,
    spec: &crate::catalog::CielSpec,
    lean: bool,
) -> Vec<String> {
    let mut v = s(&[
        "env",
        "-u",
        "PDK",
        "-u",
        "PDK_FAMILY",
        "-u",
        "PDK_ROOT",
        ciel,
        "enable",
    ]);
    v.extend(s(&["--pdk-root", pdk_root, "--pdk-family", &spec.family]));
    for lib in spec.libraries(lean) {
        v.push("-l".into());
        v.push(lib);
    }
    v.push(spec.version.clone());
    v
}

/// The ciel directory that belongs to `pdk` alone: the whole family, or only its pinned version
/// when another catalogue PDK shares the family (ihp-sg13g2 and ihp-sg13cmos5l, ADR-024).
fn ciel_own_dir(pdk: &Pdk, catalog: &Catalog) -> Option<String> {
    let c = pdk.ciel.as_ref()?;
    let shared = catalog
        .pdks
        .iter()
        .any(|p| p.name != pdk.name && p.ciel.as_ref().is_some_and(|o| o.family == c.family));
    Some(if shared {
        format!("ciel/{}/versions/{}", c.family, c.version)
    } else {
        format!("ciel/{}", c.family)
    })
}

/// Paths (relative to PDK_ROOT) that `remove` deletes.
fn remove_paths(pdk: &Pdk, catalog: &Catalog) -> Vec<String> {
    if let (Some(c), Some(dir)) = (&pdk.ciel, ciel_own_dir(pdk, catalog)) {
        let mut v = vec![dir];
        v.extend(c.variants.iter().cloned());
        return v;
    }
    pdk.remove_paths.clone()
}

fn short(h: &str) -> &str {
    &h[..h.len().min(12)]
}

fn report(pdk: &Pdk, checks: Vec<Check>, extra_libraries: Vec<String>) -> VerifyReport {
    VerifyReport {
        pdk: pdk.name.clone(),
        ok: checks.iter().all(|c| c.ok),
        checks,
        extra_libraries,
    }
}

/// The catalogue as status rows; `present` is the set of top-level PDK_ROOT entries.
pub fn status_list(catalog: &Catalog, present: Option<&HashSet<String>>) -> Vec<PdkStatus> {
    catalog
        .pdks
        .iter()
        .map(|p| PdkStatus {
            name: p.name.clone(),
            title: p.title.clone(),
            node: p.node.clone(),
            class: p.class,
            class_label: p.class.label().into(),
            flow: p.flow.to_string(),
            manufacturable: p.class.is_manufacturable(),
            banner: p.class.banner().map(String::from),
            size_gb: p.size_gb,
            installed: present.map(|set| set.contains(&p.probe)),
        })
        .collect()
}

#[cfg(test)]
mod tests;
