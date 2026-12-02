//! Running the RTL-to-GDS flow of a project: the setup that `indie flow` and the agent tools
//! (`run_flow`, `explore_config`) share (CLAUDE.md rule 3). Picks the engine from the PDK,
//! finds the Linux backend, maps the project into it, resolves step names and runs the flow.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use indie_exec::{ResolvedTool, Toolchain};
use indie_flow::librelane::{LibreLaneFlow, RamAssessment, check_runnable, resolve_step_id};
use indie_flow::orfs::{self, OrfsFlow};
use indie_flow::workdir::{WorkdirChoice, choose_workdir};
use indie_flow::wsl_mirror::WslMirror;
use indie_flow::{
    EngineKind, Flow, FlowConfig, FlowEvent, FlowRequest, FlowResult, LinuxWorkdir, PassThrough,
    WorkdirHandle, rundir,
};
use indie_pdk::{Catalog, OpenOptions, PdkManager, PdkPaths};
use indie_project::{MirrorMode, Project};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::{CancelToken, toolchain_for};

/// Environment variable naming PDKs that are already installed in the Linux backend (for
/// example `/foss/pdks` in IIC-OSIC-TOOLS), like `indie flow --pdk-root`. Read by the agent
/// tools; the model never sees or sets it.
pub const PDK_ROOT_ENV: &str = "INDIE_FLOW_PDK_ROOT";

/// The one `indie.toml` key (`[constraints]`) that an override may also set.
pub const CLOCK_PERIOD_KEY: &str = "clock_period_ns";

/// A flow ready to run: the engine, the config (with PDK paths) and the mapped project.
pub struct FlowSetup {
    pub flow: Box<dyn Flow>,
    pub cfg: FlowConfig,
    pub workdir: WorkdirHandle,
    pub ram: RamAssessment,
}

/// Builds a [`FlowSetup`]. `overrides` replace entries of `[flow.config]` (and `clock_period_ns`) for this setup
/// only; `indie.toml` is never touched.
pub type FlowFactory =
    Arc<dyn Fn(&Project, &Map<String, Value>, &CancelToken) -> Result<FlowSetup> + Send + Sync>;

/// The factory the CLI and the real agent tools use: `prepare_flow` with the PDK root from
/// [`PDK_ROOT_ENV`].
pub fn default_factory() -> FlowFactory {
    Arc::new(|project, overrides, cancel| {
        let root = std::env::var(PDK_ROOT_ENV)
            .ok()
            .filter(|s| !s.trim().is_empty());
        prepare_flow(project, root.as_deref(), overrides, cancel)
    })
}

pub fn prepare_flow(
    project: &Project,
    pdk_root: Option<&str>,
    overrides: &Map<String, Value>,
    cancel: &CancelToken,
) -> Result<FlowSetup> {
    prepare_flow_with(project, pdk_root, overrides, cancel, true)
}

/// The Linux backend a flow would run on and the workdir strategy chosen for it. Nothing is
/// started or copied. Shown by `indie flow --dry-run` and `indie doctor`.
#[derive(Debug, Clone, Serialize)]
pub struct WorkdirPlan {
    pub backend: String,
    /// The project as that backend sees it.
    pub project: String,
    /// `[backends.wsl] mirror`.
    pub mirror_setting: MirrorMode,
    #[serde(flatten)]
    pub choice: WorkdirChoice,
}

/// The backend that runs the flow's tool (`openroad` for ORFS, `librelane` otherwise), the
/// project path it sees, and the workdir strategy for them.
fn resolve_flow_backend(
    project: &Project,
    toolchain: &Toolchain,
    orfs: bool,
) -> Result<(ResolvedTool, String, WorkdirChoice)> {
    let (probe, how) = if orfs {
        (
            "openroad",
            "OpenROAD (the ORFS flow runs in the engine image)",
        )
    } else {
        ("librelane", "LibreLane")
    };
    let ll = toolchain.resolve(probe).with_context(|| {
        format!("{how} is not available in any backend. Build the engine image (engine/) or set [backends] {probe} in indie.toml")
    })?;
    let linux_root = ll
        .backend
        .to_backend_path(project.root())
        .map_err(|e| anyhow!("{e}"))?;
    let mode = project.manifest.backends.mirror_mode();
    let choice = choose_workdir(ll.backend.kind(), mode, &linux_root);
    Ok((ll, linux_root, choice))
}

pub fn flow_workdir_plan(project: &Project, toolchain: &Toolchain) -> Result<WorkdirPlan> {
    let pdk_name = project
        .manifest
        .pdk
        .as_ref()
        .map(|p| p.name.clone())
        .ok_or_else(|| anyhow!("indie.toml has no [pdk] section"))?;
    let catalog = Catalog::embedded();
    let pdk = catalog.find(&pdk_name)?;
    let orfs = FlowConfig::from_project(project, pdk, None)?.engine == EngineKind::Orfs;
    let (ll, project_path, choice) = resolve_flow_backend(project, toolchain, orfs)?;
    Ok(WorkdirPlan {
        backend: ll.backend.label(),
        project: project_path,
        mirror_setting: project.manifest.backends.mirror_mode(),
        choice,
    })
}

/// [`prepare_flow`]; with `copy` false a WSL mirror is chosen but not filled (for callers that
/// only read the setup, like `--check-ram`, and must not copy the project for that).
pub fn prepare_flow_with(
    project: &Project,
    pdk_root: Option<&str>,
    overrides: &Map<String, Value>,
    cancel: &CancelToken,
    copy: bool,
) -> Result<FlowSetup> {
    let catalog = Catalog::embedded();
    let pdk_name = project
        .manifest
        .pdk
        .as_ref()
        .map(|p| p.name.clone())
        .ok_or_else(|| {
            anyhow!("indie.toml needs a [pdk] section (name = \"sky130A\") to run the flow")
        })?;
    let pdk = catalog.find(&pdk_name)?;
    let mut cfg = FlowConfig::from_project(project, pdk, None)?;
    for (k, v) in overrides {
        match (k.as_str(), v.as_f64()) {
            (CLOCK_PERIOD_KEY, Some(ns)) => cfg.design.clock_period_ns = ns,
            _ => {
                cfg.engine_config.insert(k.clone(), v.clone());
            }
        }
    }
    let orfs = cfg.engine == EngineKind::Orfs;
    if orfs {
        orfs::check_runnable(&cfg)?;
    } else {
        check_runnable(&cfg)?;
    }

    let toolchain = Arc::new(toolchain_for(project));
    let (ll, linux_root, choice) = resolve_flow_backend(project, &toolchain, orfs)?;
    let (workdir, handle): (Arc<dyn LinuxWorkdir>, _) = if choice.is_mirror() {
        let label = ll.backend.label();
        let distro = label
            .strip_prefix("wsl:")
            .ok_or_else(|| anyhow!("the WSL backend has no distro to mirror into ({label})"))?;
        let mirror: Arc<dyn LinuxWorkdir> = Arc::new(WslMirror::new(distro));
        let handle = if copy {
            mirror.prepare(project, cancel)?
        } else {
            PassThrough::at(linux_root).prepare(project, cancel)?
        };
        (mirror, handle)
    } else {
        let wd: Arc<dyn LinuxWorkdir> = Arc::new(PassThrough::at(linux_root));
        let handle = wd.prepare(project, cancel)?;
        (wd, handle)
    };

    let paths = match pdk_root {
        Some(root) => manual_paths(&pdk.name, &pdk.dir, root, &cfg.std_cell_lib),
        None => {
            let opts = OpenOptions {
                backend: Some(ll.backend.kind()),
                docker_dir: None,
            };
            PdkManager::open(&toolchain, &opts)?.paths(
                &pdk.name,
                Some(&cfg.std_cell_lib),
                cancel,
            )?
        }
    };
    let cfg = FlowConfig {
        pdk_paths: Some(paths),
        ..cfg
    };
    let (flow, ram): (Box<dyn Flow>, _) = if orfs {
        let f = OrfsFlow::with_toolchain(toolchain, workdir);
        let ram = f.ram_assessment(&cfg);
        (Box::new(f), ram)
    } else {
        let f = LibreLaneFlow::with_toolchain(toolchain, workdir);
        let ram = f.ram_assessment(&cfg);
        (Box::new(f), ram)
    };
    Ok(FlowSetup {
        flow,
        cfg,
        workdir: handle,
        ram,
    })
}

fn manual_paths(pdk: &str, dir: &str, root: &str, std_cell_lib: &str) -> PdkPaths {
    let root = root.trim_end_matches('/').to_string();
    PdkPaths {
        pdk: pdk.to_string(),
        dir: format!("{root}/{dir}"),
        root,
        std_cell_lib: std_cell_lib.to_string(),
        liberty: Default::default(),
        lef: Vec::new(),
        tech_lef: Vec::new(),
        gds: Vec::new(),
        verilog: Vec::new(),
    }
}

/// Which steps to run. Names may be full ids or the part after the dot (`cts`).
#[derive(Debug, Clone, Default)]
pub struct StepRange {
    pub from: Option<String>,
    pub to: Option<String>,
    pub skip: Vec<String>,
    /// The run to reuse results from with `from`; default: the latest flow run.
    pub resume_from: Option<PathBuf>,
}

/// `runs/flow/<name>` for the name in `runs/flow/latest`.
pub fn latest_flow_run(project: &Project) -> Result<PathBuf> {
    let base = project.runs_dir().join(rundir::OP);
    let name = std::fs::read_to_string(base.join("latest")).map_err(|_| {
        anyhow!("there is no earlier flow run to start from; run `indie flow` once first, or pass --resume-from")
    })?;
    let dir = base.join(name.trim());
    if !dir.is_dir() {
        bail!(
            "the latest flow run {} no longer exists; pass --resume-from",
            dir.display()
        );
    }
    Ok(dir)
}

/// Creates the run directory, runs the flow and writes `run.json`. A flow that could not start
/// leaves a note in `log.txt` and returns the error.
pub fn run_prepared(
    project: &Project,
    setup: FlowSetup,
    range: &StepRange,
    events: &(dyn Fn(&FlowEvent) + Sync),
    cancel: &CancelToken,
) -> Result<FlowResult> {
    let steps = setup.flow.steps(&setup.cfg);
    let resolve = |s: &Option<String>| s.as_deref().map(|s| resolve_step_id(&steps, s)).transpose();
    let from_step = resolve(&range.from)?;
    let to_step = resolve(&range.to)?;
    let skip = range
        .skip
        .iter()
        .map(|s| resolve_step_id(&steps, s))
        .collect::<Result<Vec<_>>>()?;
    let resume_from = match &from_step {
        Some(id) if steps.first().map(|s| &s.id) != Some(id) => Some(match &range.resume_from {
            // A relative path is relative to the project root (the CLI's `--dir` may be `.`).
            Some(p) if p.is_relative() => project.root().join(p),
            Some(p) => p.clone(),
            None => latest_flow_run(project)?,
        }),
        _ => None,
    };
    let run_dir = rundir::create(&project.runs_dir())?;
    let req = FlowRequest {
        from_step,
        to_step,
        skip,
        resume_from,
        run_dir: run_dir.clone(),
        workdir: setup.workdir,
        config: setup.cfg,
    };
    let result = match setup.flow.run(req, events, cancel) {
        Ok(r) => r,
        Err(e) => {
            let _ = std::fs::write(run_dir.join("log.txt"), format!("could not run: {e:#}\n"));
            return Err(e);
        }
    };
    rundir::write_record(&result)?;
    Ok(result)
}

/// Runs `f` with a token that is cancelled when `cancel` is, or after `secs` seconds.
/// Returns the result and whether the time ran out.
pub fn with_deadline<T: Send>(
    cancel: &CancelToken,
    secs: u64,
    f: impl FnOnce(&CancelToken) -> T + Send,
) -> (T, bool) {
    let run = CancelToken::new();
    let done = AtomicBool::new(false);
    let timed_out = AtomicBool::new(false);
    let out = std::thread::scope(|s| {
        s.spawn(|| {
            let start = Instant::now();
            while !done.load(Ordering::SeqCst) {
                if cancel.is_cancelled() {
                    run.cancel();
                    break;
                }
                if start.elapsed() >= Duration::from_secs(secs) {
                    timed_out.store(true, Ordering::SeqCst);
                    run.cancel();
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let r = f(&run);
        done.store(true, Ordering::SeqCst);
        r
    });
    (out, timed_out.load(Ordering::SeqCst))
}

#[cfg(test)]
mod tests {
    use super::*;
    use indie_flow::fake::FakeFlow;
    use indie_flow::librelane::{RamEstimate, RamLevel};
    use indie_flow::{FlowSink, LinuxWorkdir};
    use std::sync::Mutex;

    /// Wraps the fake flow and remembers the path the request resumes from.
    struct Spy(FakeFlow, Arc<Mutex<Option<PathBuf>>>);
    impl Flow for Spy {
        fn id(&self) -> &str {
            self.0.id()
        }
        fn steps(&self, cfg: &FlowConfig) -> Vec<indie_flow::StepInfo> {
            self.0.steps(cfg)
        }
        fn run(&self, req: FlowRequest, ev: FlowSink<'_>, c: &CancelToken) -> Result<FlowResult> {
            *self.1.lock().unwrap() = req.resume_from.clone();
            self.0.run(req, ev, c)
        }
    }

    fn setup(project: &Project, flow: Box<dyn Flow>) -> FlowSetup {
        let pdk = Catalog::embedded().find("sky130A").unwrap();
        let cfg = FlowConfig::from_project(project, pdk, None).unwrap();
        let workdir = PassThrough::at(project.root().to_string_lossy().into_owned())
            .prepare(project, &CancelToken::new())
            .unwrap();
        FlowSetup {
            flow,
            cfg,
            workdir,
            ram: RamAssessment {
                level: RamLevel::Ok,
                estimate: RamEstimate {
                    minimum_mb: 1,
                    recommended_mb: 1,
                    basis: String::new(),
                },
                limit: None,
                message: String::new(),
            },
        }
    }

    fn project(tmp: &std::path::Path) -> Project {
        let dir = tmp.join("p");
        indie_project::templates::create(&dir, "demo", "counter").unwrap();
        let toml = std::fs::read_to_string(dir.join("indie.toml")).unwrap();
        std::fs::write(
            dir.join("indie.toml"),
            format!(
                "{toml}\n[pdk]\nname = \"sky130A\"\n\n[constraints]\nclock_port = \"clk\"\nclock_period_ns = 10.0\n"
            ),
        )
        .unwrap();
        Project::load(&dir).unwrap()
    }

    #[test]
    fn a_relative_resume_from_is_resolved_against_the_project_root() {
        let tmp = tempfile::tempdir().unwrap();
        let project = project(tmp.path());
        let seen = Arc::new(Mutex::new(None));
        let flow = Box::new(Spy(FakeFlow::sample(), seen.clone()));
        let range = StepRange {
            from: Some("OpenROAD.CTS".into()),
            resume_from: Some(PathBuf::from("./runs/flow/old")),
            ..Default::default()
        };
        run_prepared(
            &project,
            setup(&project, flow),
            &range,
            &|_| {},
            &CancelToken::new(),
        )
        .unwrap();
        let got = seen.lock().unwrap().clone().unwrap();
        assert!(got.is_absolute(), "{}", got.display());
        assert!(got.starts_with(project.root()), "{}", got.display());
        // And the containment check of the real flows accepts it.
        let handle = setup(&project, Box::new(FakeFlow::sample())).workdir;
        assert!(handle.host_to_linux(&got).is_some());
    }
}
