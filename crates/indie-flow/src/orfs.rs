//! OpenROAD-flow-scripts flow (ADR-009: ORFS through `make` targets).
//!
//! `OrfsFlow::run` for a Learning PDK (asap7, nangate45, gt2n, osu025):
//!
//! 1. plans the request with [`plan_steps`] against the six ORFS stages ([`orfs_steps`]: one
//!    step per `make` target `synth floorplan place cts route finish`);
//! 2. writes the run's inputs into the run directory: `config.mk` (an ORFS design config made
//!    from `indie.toml` plus the `[flow.config]` passthrough), `constraint.sdc` (from
//!    `[constraints]`) and `reproduce.txt` (the `make` command, for running it by hand);
//! 3. for `--from <step>`: copies the results of the earlier steps out of the `resume_from` run
//!    (modification times kept, so `make` sees them as up to date);
//! 4. runs `make -C <orfs>/flow <target>` per step in the Linux backend as an argument vector
//!    through `indie-exec` (cancel kills the process tree), streams its output as events and
//!    reads ORFS's per-stage `logs/<platform>/<design>/base/N_*.json` into [`FlowMetrics`]
//!    through [`ORFS_METRICS`];
//! 5. syncs the run directory back through the [`LinuxWorkdir`].
//!
//! ORFS is not bundled: the flow looks for a checkout at `<PDK_ROOT>/orfs` (where the PDK manager
//! puts it, ADR-014) or at `[flow.config] ORFS_DIR` (a path in the Linux backend). Everything
//! here was confirmed against [`ORFS_COMMIT`], the revision the engine image's OpenROAD was built
//! for. The flow refuses fabrication PDKs (those go to LibreLane) and puts the PDK's banner
//! ("Predictive PDK, not manufacturable") in the summary of every Learning PDK run
//! (CLAUDE.md rule 5).

use std::collections::{HashSet, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};
use indie_exec::process::Stream;
use indie_exec::{Arg, CancelToken, LineSink, Output, ResolvedTool, Toolchain};
use indie_tools::{Diagnostic, Severity};
use serde_json::{Map, Value};

use crate::config::FlowConfig;
use crate::event::{FlowEvent, FlowSink};
use crate::flow::Flow;
use crate::librelane::ram::{self, DesignSize, MemLimit, RamAssessment, RamEstimate};
use crate::metrics::{FlowMetrics, ORFS_METRICS};
use crate::plan::{StepAction, plan_steps};
use crate::request::FlowRequest;
use crate::result::{FlowResult, ResultBuilder, artifact_kind};
use crate::step::{StepInfo, StepState};
use crate::workdir::{LinuxWorkdir, WorkdirHandle};

pub const TASK: &str = "6B-orfs";

/// The OpenROAD-flow-scripts commit this flow was confirmed against. It is the commit recorded in
/// the engine image (`/foss/tools/openroad/ORFS_COMMIT`), so its scripts match the image's
/// OpenROAD (26Q4-2518-g7b26270095). The PDK manager's own pin (`pdks.toml`) is older: see
/// `docs/status/6B-orfs.md`.
pub const ORFS_COMMIT: &str = "6922ff9e253c9a1fd431c44f09de6d56dea4ad70";

/// The `[flow.config]` key that points at an ORFS checkout (a path in the Linux backend).
pub const ORFS_DIR_KEY: &str = "ORFS_DIR";

/// The flow variant ORFS uses unless told otherwise; part of every result path.
const VARIANT: &str = "base";

struct StepDef {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    /// The `make` target.
    target: &'static str,
    /// ORFS numbers its stages (`1_synth`, `2_floorplan`, ...); the files of a stage start with it.
    stage: u8,
}

const STEPS: &[StepDef] = &[
    StepDef {
        id: "synth",
        name: "Synthesis",
        description: "Yosys synthesis to the platform's cells",
        target: "synth",
        stage: 1,
    },
    StepDef {
        id: "floorplan",
        name: "Floorplan",
        description: "Die and core size, tap cells, power grid",
        target: "floorplan",
        stage: 2,
    },
    StepDef {
        id: "place",
        name: "Placement",
        description: "Global placement, I/O placement, resizing, detailed placement",
        target: "place",
        stage: 3,
    },
    StepDef {
        id: "cts",
        name: "Clock tree",
        description: "TritonCTS clock tree synthesis and timing repair",
        target: "cts",
        stage: 4,
    },
    StepDef {
        id: "route",
        name: "Routing",
        description: "Global route, detailed route, filler cells",
        target: "route",
        stage: 5,
    },
    StepDef {
        id: "finish",
        name: "Finish",
        description: "Fill, final reports, parasitics and the GDS stream-out",
        target: "finish",
        stage: 6,
    },
];

/// The steps of the ORFS flow in order. Needs no tools and no PDK; no step can be skipped.
pub fn orfs_steps() -> Vec<StepInfo> {
    STEPS
        .iter()
        .map(|s| StepInfo::new(s.id, s.name, false, s.description))
        .collect()
}

// ------------------------------------------------------------------------------ the config

fn make_value(key: &str, v: &Value) -> Result<String> {
    let text = match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => (if *b { "1" } else { "0" }).to_string(),
        Value::Array(items) => items
            .iter()
            .map(|i| make_value(key, i))
            .collect::<Result<Vec<_>>>()?
            .join(" "),
        _ => bail!(
            "[flow.config] {key}: only strings, numbers, booleans and lists can go into config.mk"
        ),
    };
    if text.contains(['\n', '\r']) {
        bail!("[flow.config] {key}: a value cannot contain a line break");
    }
    // `$(shell ...)` in a make variable would run a command: keep every value literal.
    Ok(text.replace('$', "$$").replace('#', "\\#"))
}

fn valid_var_name(k: &str) -> bool {
    !k.is_empty()
        && !k.starts_with(|c: char| c.is_ascii_digit())
        && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The SDC for `[constraints]`: one clock and 20 % input and output delays. The period is
/// converted from ns into the platform's own time unit inside the file (`sta::time_ui_sta`
/// gives the seconds per user unit: 1ps on ASAP7, 1ns on Nangate45), so no table of PDK units
/// is needed.
pub fn orfs_sdc(cfg: &FlowConfig) -> Result<String> {
    let port = &cfg.design.clock_port;
    if port.is_empty() || port.contains(|c: char| c.is_whitespace() || "{}[]\\$;\"".contains(c)) {
        bail!("[constraints] clock_port \"{port}\" cannot be used in an SDC file");
    }
    let ns = cfg.design.clock_period_ns;
    if !(ns.is_finite() && ns > 0.0) {
        bail!("[constraints] clock_period_ns must be a positive number");
    }
    Ok(format!(
        "# Generated by indie from [constraints]. The period is in ns, converted to the library's unit.\n\
         set clk_port [get_ports {{{port}}}]\n\
         set clk_period [expr {{{ns:?} * 1e-9 / [sta::time_ui_sta 1]}}]\n\
         create_clock -name clk -period $clk_period $clk_port\n\
         set io_delay [expr {{$clk_period * 0.2}}]\n\
         set_input_delay $io_delay -clock clk [all_inputs -no_clocks]\n\
         set_output_delay $io_delay -clock clk [all_outputs]\n"
    ))
}

/// `config.mk` for a run: what `indie.toml` says (platform, top, sources, SDC) plus the
/// `[flow.config]` passthrough, which wins over the derived values. `sdc` is the Linux path of
/// the generated SDC (unless the user sets `SDC_FILE`). Source paths are Linux paths.
pub fn orfs_config_mk(cfg: &FlowConfig, wd: &WorkdirHandle, sdc: &str) -> Result<String> {
    let linux = |p: &PathBuf| -> Result<String> {
        let l = wd.host_to_linux(p).ok_or_else(|| {
            anyhow!(
                "{} is outside the project ({}), so the Linux tools cannot see it",
                p.display(),
                wd.host_root.display()
            )
        })?;
        if l.contains(char::is_whitespace) {
            bail!("{l}: ORFS cannot read source paths with spaces");
        }
        Ok(l)
    };
    let list = |ps: &[PathBuf]| -> Result<String> {
        Ok(ps.iter().map(linux).collect::<Result<Vec<_>>>()?.join(" "))
    };
    let mut vars: Vec<(String, String)> = vec![
        ("PLATFORM".into(), cfg.pdk.clone()),
        ("DESIGN_NAME".into(), cfg.design.top.clone()),
        ("DESIGN_NICKNAME".into(), cfg.design.top.clone()),
        ("VERILOG_FILES".into(), list(&cfg.design.sources)?),
        ("SDC_FILE".into(), sdc.to_string()),
    ];
    if !cfg.design.include_dirs.is_empty() {
        vars.push((
            "VERILOG_INCLUDE_DIRS".into(),
            list(&cfg.design.include_dirs)?,
        ));
    }
    if !cfg.engine_config.contains_key("DIE_AREA") {
        vars.push(("CORE_UTILIZATION".into(), "40".into()));
    }
    for (k, v) in &cfg.engine_config {
        if k == ORFS_DIR_KEY {
            continue;
        }
        if !valid_var_name(k) {
            bail!("[flow.config] {k:?} is not a make variable name");
        }
        let value = match v {
            // A project-relative (or Windows) SDC path becomes the Linux path, like the sources.
            Value::String(s) if k == "SDC_FILE" && !s.starts_with('/') => {
                make_value(k, &Value::String(linux(&wd.host_root.join(s))?))?
            }
            _ => make_value(k, v)?,
        };
        match vars.iter_mut().find(|(name, _)| name == k) {
            Some(slot) => slot.1 = value,
            None => vars.push((k.clone(), value)),
        }
    }
    let mut out = String::from(
        "# Generated by indie from indie.toml. A plain ORFS design config: see reproduce.txt.\n",
    );
    for (k, v) in vars {
        out.push_str(&format!("export {k} = {v}\n"));
    }
    Ok(out)
}

// ------------------------------------------------------------------------------- the runner

/// Where the tools are in the Linux backend. ORFS's `make` needs them as variables, because its
/// defaults point into an ORFS source build.
#[derive(Debug, Clone)]
pub struct ToolPaths {
    pub openroad: String,
    pub yosys: String,
    pub sta: Option<String>,
}

/// One `make` invocation.
pub struct MakeLaunch {
    /// The arguments after `make`.
    pub args: Vec<String>,
    /// The process working directory on the host (the project root).
    pub cwd: PathBuf,
}

/// How `make` is started. [`ToolchainRunner`] does it through `indie-exec`; tests use a scripted
/// runner that replays a real run.
pub trait MakeRunner: Send + Sync {
    /// Which backend runs the flow (`docker:<image>`, `wsl:<distro>`, `native`).
    fn describe(&self) -> Result<String>;
    fn tools(&self) -> Result<ToolPaths>;
    /// Runs `make` to completion. `sink` gets every output line while it runs.
    fn run(&self, launch: &MakeLaunch, cancel: &CancelToken, sink: LineSink<'_>) -> Result<Output>;
    /// The memory the backend has (for the RAM guard). `None` when it cannot be read.
    fn memory_limit(&self) -> Option<MemLimit> {
        None
    }
}

/// Runs `make` in the backend where `openroad` resolves, as `env make <args>`.
pub struct ToolchainRunner {
    toolchain: Arc<Toolchain>,
}

impl ToolchainRunner {
    pub fn new(toolchain: Arc<Toolchain>) -> Self {
        Self { toolchain }
    }

    fn openroad(&self) -> Result<ResolvedTool> {
        self.toolchain.resolve("openroad").context(
            "OpenROAD is not available in any backend (the flow needs the engine image, a WSL distro with OpenROAD, or a Linux install)",
        )
    }
}

impl MakeRunner for ToolchainRunner {
    fn describe(&self) -> Result<String> {
        Ok(self.openroad()?.backend.label())
    }

    fn tools(&self) -> Result<ToolPaths> {
        let or = self.openroad()?;
        let label = or.backend.label();
        let same = |name: &str| {
            self.toolchain
                .resolve(name)
                .ok()
                .filter(|t| t.backend.label() == label)
                .map(|t| t.program)
        };
        Ok(ToolPaths {
            yosys: same("yosys").ok_or_else(|| {
                anyhow!("Yosys is not in the backend that has OpenROAD ({label})")
            })?,
            sta: same("sta"),
            openroad: or.program,
        })
    }

    fn run(&self, launch: &MakeLaunch, cancel: &CancelToken, sink: LineSink<'_>) -> Result<Output> {
        let tool = ResolvedTool {
            name: "make".into(),
            program: "/usr/bin/env".into(),
            backend: self.openroad()?.backend,
        };
        let mut args = vec![Arg::Lit("make".into())];
        args.extend(launch.args.iter().cloned().map(Arg::Lit));
        tool.run(&args, &launch.cwd, None, cancel, sink)
            .map_err(|e| anyhow!("{e}"))
    }

    fn memory_limit(&self) -> Option<MemLimit> {
        crate::librelane::backend_memory_limit(&self.openroad().ok()?.backend)
    }
}

// ----------------------------------------------------------------------------- the RAM guard

/// What an ORFS run needs. Measured: `aes` (45 KB of RTL, 12k to 33k cells) on ASAP7 peaked at
/// 2.6 GiB (detailed routing) in the engine image, so the LibreLane rule of thumb (a base figure
/// plus 6 MiB per KiB of RTL) fits; GT2N's base is the 16 GB its catalogue note asks for.
pub fn ram_estimate(cfg: &FlowConfig) -> RamEstimate {
    let base: u64 = if cfg.pdk == "gt2n" { 16384 } else { 2048 };
    let kib = DesignSize::from_files(&cfg.design.sources)
        .rtl_bytes
        .div_ceil(1024);
    let minimum = base + kib * 6;
    RamEstimate {
        minimum_mb: minimum,
        recommended_mb: minimum + 2048,
        basis: format!(
            "{base} MiB for the {} flow + {} MiB for {kib} KiB of RTL, +2048 MiB headroom",
            cfg.pdk,
            kib * 6
        ),
    }
}

// --------------------------------------------------------------------------------- the flow

pub struct OrfsFlow {
    runner: Arc<dyn MakeRunner>,
    workdir: Arc<dyn LinuxWorkdir>,
}

impl OrfsFlow {
    pub fn new(runner: Arc<dyn MakeRunner>, workdir: Arc<dyn LinuxWorkdir>) -> Self {
        Self { runner, workdir }
    }

    /// The usual setup: `make` runs in the toolchain's backend.
    pub fn with_toolchain(toolchain: Arc<Toolchain>, workdir: Arc<dyn LinuxWorkdir>) -> Self {
        Self::new(Arc::new(ToolchainRunner::new(toolchain)), workdir)
    }

    pub fn backend_label(&self) -> Result<String> {
        self.runner.describe()
    }

    /// The RAM guard (the one of the LibreLane flow): it only advises, it never stops a run.
    pub fn ram_assessment(&self, cfg: &FlowConfig) -> RamAssessment {
        ram::assess(ram_estimate(cfg), self.runner.memory_limit())
    }
}

/// Refuses what this flow must not run: fabrication PDKs belong to LibreLane.
pub fn check_runnable(cfg: &FlowConfig) -> Result<()> {
    if cfg.pdk_class.is_manufacturable() {
        bail!(
            "{} is not a learning PDK. The OpenROAD-flow-scripts flow runs only the learning PDKs; use the LibreLane flow",
            cfg.pdk
        );
    }
    Ok(())
}

/// The ORFS checkout in the Linux backend: `[flow.config] ORFS_DIR`, else `<PDK_ROOT>/orfs`.
fn orfs_dir(cfg: &FlowConfig) -> Result<String> {
    if let Some(v) = cfg.engine_config.get(ORFS_DIR_KEY) {
        let d = v.as_str().filter(|s| s.starts_with('/')).ok_or_else(|| {
            anyhow!("[flow.config] {ORFS_DIR_KEY} must be an absolute Linux path")
        })?;
        return Ok(d.trim_end_matches('/').to_string());
    }
    let paths = cfg.pdk_paths.as_ref().ok_or_else(|| {
        anyhow!(
            "the {0} PDK is not installed in the Linux backend (`indie pdk install {0}`), and [flow.config] {ORFS_DIR_KEY} is not set",
            cfg.pdk
        )
    })?;
    Ok(format!("{}/orfs", paths.root.trim_end_matches('/')))
}

fn quote(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-=:+@%<>".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Where ORFS puts its files below `<run dir>/orfs` (its `WORK_HOME`).
struct Layout {
    work: PathBuf,
    platform: String,
    nick: String,
}

impl Layout {
    fn dir(&self, kind: &str) -> PathBuf {
        self.work
            .join(kind)
            .join(&self.platform)
            .join(&self.nick)
            .join(VARIANT)
    }
}

impl Flow for OrfsFlow {
    fn id(&self) -> &str {
        "orfs"
    }

    fn steps(&self, _cfg: &FlowConfig) -> Vec<StepInfo> {
        orfs_steps()
    }

    fn run(
        &self,
        req: FlowRequest,
        events: FlowSink<'_>,
        cancel: &CancelToken,
    ) -> Result<FlowResult> {
        let cfg = &req.config;
        check_runnable(cfg)?;
        let steps = self.steps(cfg);
        let plan = plan_steps(&steps, &req).map_err(|e| anyhow!("{e}"))?;
        let orfs = orfs_dir(cfg)?;
        let tools = self.runner.tools()?;
        let wd = &req.workdir;
        let run_linux = wd.host_to_linux(&req.run_dir).ok_or_else(|| {
            anyhow!(
                "the run directory {} is outside the project",
                req.run_dir.display()
            )
        })?;

        // The inputs of the run.
        std::fs::create_dir_all(&req.run_dir)
            .with_context(|| format!("creating {}", req.run_dir.display()))?;
        std::fs::write(req.run_dir.join("constraint.sdc"), orfs_sdc(cfg)?)
            .context("writing constraint.sdc")?;
        std::fs::write(
            req.run_dir.join("config.mk"),
            orfs_config_mk(cfg, wd, &format!("{run_linux}/constraint.sdc"))?,
        )
        .context("writing config.mk")?;
        let layout = Layout {
            work: req.run_dir.join("orfs"),
            platform: cfg.pdk.clone(),
            nick: cfg.design.top.clone(),
        };
        let make_args = |target: &str| -> Vec<String> {
            let mut a = vec![
                "-C".into(),
                format!("{orfs}/flow"),
                format!("DESIGN_CONFIG={run_linux}/config.mk"),
                format!("WORK_HOME={run_linux}/orfs"),
                format!("OPENROAD_EXE={}", tools.openroad),
                format!("YOSYS_EXE={}", tools.yosys),
            ];
            if let Some(sta) = &tools.sta {
                a.push(format!("OPENSTA_EXE={sta}"));
            }
            a.push(target.to_string());
            a
        };
        let by_hand = std::iter::once("make".to_string())
            .chain(make_args("<target>"))
            .map(|a| quote(&a))
            .collect::<Vec<_>>()
            .join(" ");
        std::fs::write(
            req.run_dir.join("reproduce.txt"),
            format!(
                "# Run one step by hand in the same Linux environment (engine container, WSL distro):\n\
                 #   {by_hand}\n\
                 # ORFS checkout: {orfs} (confirmed against commit {ORFS_COMMIT}).\n"
            ),
        )
        .context("writing reproduce.txt")?;

        // `--from <step>`: take the earlier steps from the previous run.
        if let Some(first) = plan.iter().position(|p| p.action == StepAction::Run)
            && first > 0
            && let Some(prev) = &req.resume_from
        {
            reuse_previous(prev, &layout, STEPS[first].stage).with_context(|| {
                format!(
                    "taking the steps before '{}' from {}",
                    steps[first].id,
                    prev.display()
                )
            })?;
        }

        // A copying workdir (the WSL mirror) must receive the inputs written above and the steps
        // taken over from the earlier run.
        let rel = req
            .run_dir
            .strip_prefix(&wd.host_root)
            .map(Path::to_path_buf)
            .unwrap_or_default();
        self.workdir
            .push(wd, std::slice::from_ref(&rel), cancel)
            .context("copying the run inputs into the Linux workdir")?;

        let em = Emitter::new(events, &req, cfg);
        em.emit(FlowEvent::FlowStarted {
            flow: "orfs".into(),
            run_dir: req.run_dir.clone(),
            steps: steps.clone(),
        });

        let mut failed: Option<String> = None;
        let mut cancelled = false;
        let mut ran = 0;
        for (def, p) in STEPS.iter().zip(&plan) {
            let id = def.id.to_string();
            let finished = |state, duration_ms, metrics| FlowEvent::StepFinished {
                id: id.clone(),
                state,
                duration_ms,
                metrics,
            };
            if p.action != StepAction::Run || failed.is_some() || cancelled || cancel.is_cancelled()
            {
                cancelled |= cancel.is_cancelled();
                em.emit(finished(StepState::Skipped, 0, FlowMetrics::default()));
                continue;
            }
            em.emit(FlowEvent::StepStarted { id: id.clone() });
            em.begin_step(&id);
            let started = Instant::now();
            let out = self
                .runner
                .run(
                    &MakeLaunch {
                        args: make_args(def.target),
                        cwd: wd.host_root.clone(),
                    },
                    cancel,
                    &|s, l| em.line(s, l),
                )
                .with_context(|| format!("starting make for step '{id}'"))?;
            let ms = started.elapsed().as_millis() as u64;
            if cancel.is_cancelled() || out.cancelled {
                cancelled = true;
                em.emit(finished(StepState::Skipped, ms, FlowMetrics::default()));
                continue;
            }
            if !out.success() {
                let why = if out.timed_out {
                    "make timed out".to_string()
                } else {
                    format!("make exited with code {:?}", out.exit_code)
                };
                em.emit(FlowEvent::Diagnostic {
                    id: id.clone(),
                    diagnostic: Diagnostic::new(
                        Severity::Error,
                        "orfs",
                        format!("step '{id}' failed: {why}\n{}", em.tail()),
                    ),
                });
                em.emit(finished(StepState::Fail, ms, FlowMetrics::default()));
                failed = Some(format!("step '{id}' failed ({why})"));
                continue;
            }
            let metrics = stage_metrics(&layout.dir("logs"), def.stage);
            for (kind, path) in step_artifacts(&layout, def) {
                em.emit(FlowEvent::Artifact {
                    id: id.clone(),
                    kind: kind.into(),
                    path,
                });
            }
            // Finished, but the timing is not met.
            let state = if metrics.wns_ns.is_some_and(|w| w < 0.0) {
                StepState::Warn
            } else {
                StepState::Ok
            };
            em.emit(finished(state, ms, metrics));
            ran += 1;
        }

        // The results of the steps that ran reach the host even after a failure or a cancel.
        let sync = self.workdir.sync_back(wd, &[rel]);
        em.finish(failed, cancelled, ran, sync.err())
    }
}

// ---------------------------------------------------------------------- rerun from a step

/// Copies what the steps before `first_stage` produced from the previous run, keeping
/// modification times (`make` then sees those results as up to date). Files of stage N and later
/// stay behind, so `make` rebuilds them.
fn reuse_previous(prev: &Path, layout: &Layout, first_stage: u8) -> Result<()> {
    if !prev.join("orfs").is_dir() {
        bail!("{} has no ORFS results", prev.display());
    }
    let before = Layout {
        work: prev.join("orfs"),
        platform: layout.platform.clone(),
        nick: layout.nick.clone(),
    };
    for kind in ["results", "logs", "reports", "objects"] {
        let src = before.dir(kind);
        if src.is_dir() {
            copy_tree(&src, &layout.dir(kind), &|name| match name
                .chars()
                .next()
                .and_then(|c| c.to_digit(10))
            {
                Some(d) => d < u32::from(first_stage),
                None => true,
            })?;
        }
    }
    // The binary liberty cache is shared by designs.
    let blibs = prev.join("orfs/objects/binary_libs");
    if blibs.is_dir() {
        copy_tree(&blibs, &layout.work.join("objects/binary_libs"), &|_| true)?;
    }
    Ok(())
}

fn copy_tree(from: &Path, to: &Path, keep_top: &dyn Fn(&str) -> bool) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        if !keep_top(&name) {
            continue;
        }
        let dest = to.join(&name);
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &dest, &|_| true)?;
        } else {
            std::fs::copy(e.path(), &dest)?;
            std::fs::OpenOptions::new()
                .write(true)
                .open(&dest)?
                .set_modified(e.metadata()?.modified()?)?;
        }
    }
    Ok(())
}

// ------------------------------------------------------------------------------ the metrics

/// ORFS's metric files can hold bare `Infinity` and `NaN`, which are not JSON.
/// shortcut: a text replace, so a metric *name* containing "NaN" would be damaged; none does.
pub fn parse_metrics_json(text: &str) -> Option<Map<String, Value>> {
    let fixed = text
        .replace("-Infinity", "null")
        .replace("Infinity", "null")
        .replace("NaN", "null");
    match serde_json::from_str::<Value>(&fixed).ok()? {
        Value::Object(o) => Some(o),
        _ => None,
    }
}

/// `1ps` or `1ns` (`run__flow__platform__time_units`) as a factor to ns.
fn time_unit_ns(text: &str) -> Option<f64> {
    let t = text.trim();
    let split = t.find(|c: char| c.is_ascii_alphabetic())?;
    let n: f64 = t[..split].trim().parse().ok()?;
    let unit = match &t[split..] {
        "fs" => 1e-6,
        "ps" => 1e-3,
        "ns" => 1.0,
        "us" => 1e3,
        _ => return None,
    };
    Some(n * unit)
}

fn json_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    v.sort();
    v
}

fn in_stage(f: &Path, stage: u8) -> bool {
    f.file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with(&format!("{stage}_")))
}

/// The platform's time unit, from any stage file that reports it (the floorplan does).
fn platform_time_unit_ns(logs: &Path) -> Option<f64> {
    json_files(logs).iter().find_map(|f| {
        let m = parse_metrics_json(&std::fs::read_to_string(f).ok()?)?;
        time_unit_ns(m.get("run__flow__platform__time_units")?.as_str()?)
    })
}

/// Metrics worth keeping under `FlowMetrics::extra`, by the name without the stage prefix.
const EXTRA_METRICS: &[&str] = &[
    "design__instance__count",
    "design__die__area",
    "design__core__area",
    "design__violations",
    "timing__drv__setup_violation_count",
    "timing__drv__hold_violation_count",
    "flow__warnings__count",
    "flow__errors__count",
];

/// The metrics of one stage: its `N_*.json` files merged in order (later files win), mapped
/// through [`ORFS_METRICS`]. ORFS prefixes every name with the stage that wrote it
/// (`floorplan__`, `detailedplace__`, `cts__`, ...) and the table names the last stage
/// (`finish__`), so the prefix is swapped. Timing is in the platform's unit (ps on ASAP7):
/// converted to ns, and left out while that unit is not known yet (the floorplan is the first
/// stage that writes it).
pub fn stage_metrics(logs: &Path, stage: u8) -> FlowMetrics {
    let mut flat = Map::new();
    for f in json_files(logs).into_iter().filter(|f| in_stage(f, stage)) {
        let Some(m) = std::fs::read_to_string(&f)
            .ok()
            .and_then(|t| parse_metrics_json(&t))
        else {
            continue;
        };
        for (k, v) in m {
            if let Some((p, rest)) = k.split_once("__")
                && p != "run"
            {
                flat.insert(format!("finish__{rest}"), v.clone());
            }
            flat.insert(k, v);
        }
    }
    let mut m = FlowMetrics::from_flat(&flat, ORFS_METRICS);
    match platform_time_unit_ns(logs) {
        Some(u) => {
            for f in [&mut m.wns_ns, &mut m.tns_ns, &mut m.whs_ns] {
                *f = f.map(|v| v * u);
            }
        }
        None => (m.wns_ns, m.tns_ns, m.whs_ns) = (None, None, None),
    }
    for k in EXTRA_METRICS {
        if let Some(v) = flat.get(&format!("finish__{k}")).filter(|v| v.is_number()) {
            m.extra.insert((*k).to_string(), v.clone());
        }
    }
    m
}

/// The files a step leaves behind, if they exist. Host paths.
fn step_artifacts(layout: &Layout, def: &StepDef) -> Vec<(&'static str, PathBuf)> {
    let res = layout.dir("results");
    let rep = layout.dir("reports");
    let n = def.stage;
    let mut want: Vec<(&'static str, PathBuf)> = match n {
        1 => vec![
            (artifact_kind::NETLIST, res.join("1_synth.v")),
            (artifact_kind::ODB, res.join("1_synth.odb")),
            (artifact_kind::SDC, res.join("1_synth.sdc")),
        ],
        2..=5 => {
            // ORFS names the stage files after the step: 2_floorplan, 3_place, 4_cts, 5_route.
            let stem = format!("{n}_{}", def.id);
            vec![
                (artifact_kind::ODB, res.join(format!("{stem}.odb"))),
                (artifact_kind::SDC, res.join(format!("{stem}.sdc"))),
            ]
        }
        _ => vec![
            (artifact_kind::GDS, res.join("6_final.gds")),
            (artifact_kind::DEF, res.join("6_final.def")),
            (artifact_kind::ODB, res.join("6_final.odb")),
            (artifact_kind::NETLIST, res.join("6_final.v")),
            (artifact_kind::SDC, res.join("6_final.sdc")),
            (artifact_kind::SPEF, res.join("6_final.spef")),
            (artifact_kind::REPORT_STA, rep.join("6_finish.rpt")),
        ],
    };
    if n == 5 {
        want.push((artifact_kind::REPORT_DRC, rep.join("5_route_drc.rpt")));
        want.push((artifact_kind::REPORT_ANTENNA, rep.join("drt_antennas.log")));
    }
    // The stage's own metrics file (the last one is the most complete).
    if let Some(last) = json_files(&layout.dir("logs"))
        .into_iter()
        .rfind(|f| in_stage(f, n))
    {
        want.push((artifact_kind::METRICS, last));
    }
    want.into_iter().filter(|(_, p)| p.is_file()).collect()
}

// ------------------------------------------------------------------ events and diagnostics

/// `[ERROR XXX-0001] text` and `[WARNING XXX-0001] text` (OpenROAD, OpenSTA) and Yosys's
/// `ERROR: text` and `Warning: text`.
fn parse_diagnostic(line: &str) -> Option<Diagnostic> {
    let l = line.trim_start();
    if let Some(rest) = l.strip_prefix('[') {
        let (head, msg) = rest.split_once(']')?;
        let (sev, code) = head.split_once(' ')?;
        let severity = match sev {
            "ERROR" => Severity::Error,
            "WARNING" => Severity::Warning,
            _ => return None,
        };
        return Some(
            Diagnostic::new(severity, "openroad", msg.trim()).with_code(Some(code.to_string())),
        );
    }
    let (severity, msg) = match l.strip_prefix("ERROR: ") {
        Some(m) => (Severity::Error, m),
        None => (Severity::Warning, l.strip_prefix("Warning: ")?),
    };
    Some(Diagnostic::new(severity, "yosys", msg.trim()))
}

const TAIL: usize = 12;
const MAX_WARNINGS_PER_STEP: usize = 50;

#[derive(Default)]
struct Current {
    id: String,
    seen: HashSet<(Option<String>, String)>,
    warnings: usize,
    tail: VecDeque<String>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Forwards events (also into the result builder) and turns `make`'s output into log events,
/// diagnostics and `log.txt`. Lines arrive on two reader threads, so the state is locked; the
/// lock is held while an event is forwarded, which keeps the order of the output.
struct Emitter<'a> {
    sink: FlowSink<'a>,
    builder: Mutex<Option<ResultBuilder>>,
    log: Mutex<Option<std::fs::File>>,
    current: Mutex<Current>,
    banner: Option<&'static str>,
}

impl<'a> Emitter<'a> {
    fn new(sink: FlowSink<'a>, req: &FlowRequest, cfg: &FlowConfig) -> Self {
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(req.run_dir.join("log.txt"))
            .ok();
        Self {
            sink,
            builder: Mutex::new(Some(ResultBuilder::new(
                "orfs",
                &cfg.pdk,
                req.run_dir.clone(),
            ))),
            log: Mutex::new(log),
            current: Mutex::new(Current::default()),
            banner: cfg.pdk_class.banner(),
        }
    }

    fn emit(&self, ev: FlowEvent) {
        if let Some(b) = lock(&self.builder).as_mut() {
            b.observe(&ev);
        }
        (self.sink)(&ev);
    }

    fn begin_step(&self, id: &str) {
        *lock(&self.current) = Current {
            id: id.to_string(),
            ..Default::default()
        };
    }

    fn tail(&self) -> String {
        lock(&self.current)
            .tail
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// One line of `make`'s output (called from the reader threads).
    fn line(&self, _stream: Stream, line: &str) {
        let mut cur = lock(&self.current);
        if let Some(f) = lock(&self.log).as_mut() {
            let _ = writeln!(f, "[{}] {line}", cur.id);
        }
        if !line.trim().is_empty() {
            if cur.tail.len() == TAIL {
                cur.tail.pop_front();
            }
            cur.tail.push_back(line.to_string());
        }
        let id = cur.id.clone();
        self.emit(FlowEvent::StepLog {
            id: id.clone(),
            line: line.to_string(),
        });
        if let Some(d) = parse_diagnostic(line) {
            // OpenSTA repeats one warning a thousand times: show each message once.
            if !cur.seen.insert((d.code.clone(), d.message.clone())) {
                return;
            }
            if d.severity == Severity::Warning {
                cur.warnings += 1;
                if cur.warnings > MAX_WARNINGS_PER_STEP {
                    return;
                }
            }
            self.emit(FlowEvent::Diagnostic { id, diagnostic: d });
        }
    }

    fn finish(
        self,
        failed: Option<String>,
        cancelled: bool,
        ran: usize,
        sync_error: Option<anyhow::Error>,
    ) -> Result<FlowResult> {
        let mut summary = match (&failed, cancelled) {
            (_, true) => "cancelled".to_string(),
            (Some(f), _) => f.clone(),
            (None, _) => format!("{ran} steps finished"),
        };
        if let Some(e) = &sync_error {
            summary.push_str(&format!(
                "; could not copy the run directory back to the project: {e:#}"
            ));
        }
        // CLAUDE.md rule 5: the banner travels with every result of a Learning PDK.
        if let Some(b) = self.banner {
            summary.push_str(&format!(". {b}"));
        }
        let ok = failed.is_none() && !cancelled && sync_error.is_none();
        self.emit(FlowEvent::FlowFinished {
            ok,
            cancelled,
            summary,
        });
        lock(&self.builder)
            .take()
            .map(ResultBuilder::build)
            .ok_or_else(|| anyhow!("the result was already taken"))
    }
}

#[cfg(test)]
mod tests;
