//! LibreLane flow (ADR-009, ADR-015): LibreLane's Python API behind the `shim/` process.
//!
//! `LibreLaneFlow::run` does five things:
//!
//! 1. plans the request with [`plan_steps`] against LibreLane's Classic step list
//!    ([`classic_steps`], generated from the real flow by `shim/run_librelane.py --list-steps`);
//! 2. writes the run's inputs into the run directory: `config.json` (a LibreLane configuration
//!    from `indie.toml`, usable by hand), `request.json`, `reproduce.txt` and a copy of the shim;
//! 3. starts the shim in the Linux backend (an argument vector through `indie-exec`, so cancel
//!    kills the whole process tree) and reads its stdout as JSON lines ([`FlowEvent`]);
//! 4. maps what comes back: Linux paths to host paths, LibreLane's raw metric names to
//!    [`FlowMetrics`] through [`LIBRELANE_METRICS`] (the one mapping table);
//! 5. syncs the run directory back through the [`LinuxWorkdir`] and returns the
//!    [`FlowResult`] built from the same events it forwarded.
//!
//! Learning PDKs are refused here: LibreLane is for the Fab PDKs, and Learning PDKs go to ORFS
//! (CLAUDE.md rule 5).

pub mod ram;

#[cfg(test)]
mod tests;

use std::collections::{HashSet, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use indie_exec::process::Stream;
use indie_exec::{Arg, CancelToken, LineSink, Output, ResolvedTool, Toolchain};
use indie_tools::{Diagnostic, Severity};
use serde_json::{Map, Value, json};

use crate::config::{EngineKind, FlowConfig};
use crate::event::{FlowEvent, FlowSink};
use crate::flow::Flow;
use crate::metrics::{FlowMetrics, KEYS, LIBRELANE_METRICS};
use crate::plan::plan_steps;
use crate::request::FlowRequest;
use crate::result::{FlowResult, ResultBuilder, artifact_kind};
use crate::step::{StepInfo, StepState};
use crate::workdir::{LinuxWorkdir, WorkdirHandle};

pub use ram::{MemLimit, RamAssessment, RamEstimate, RamLevel};

/// The version of the request/event protocol the embedded shim speaks.
pub const PROTOCOL_VERSION: u32 = 1;
/// The LibreLane version the step list and the metric table were taken from.
pub const LIBRELANE_VERSION: &str = "3.1.0.dev6";

// The shim, embedded so a run directory always carries the exact code that ran in it.
const SHIM_FILES: &[(&str, &str)] = &[
    (
        "run_librelane.py",
        include_str!("../../../shim/run_librelane.py"),
    ),
    (
        "indie_shim/__init__.py",
        include_str!("../../../shim/indie_shim/__init__.py"),
    ),
    (
        "indie_shim/env.py",
        include_str!("../../../shim/indie_shim/env.py"),
    ),
    (
        "indie_shim/events.py",
        include_str!("../../../shim/indie_shim/events.py"),
    ),
    (
        "indie_shim/librelane_runner.py",
        include_str!("../../../shim/indie_shim/librelane_runner.py"),
    ),
];

const CLASSIC_STEPS_JSON: &str = include_str!("../../../shim/data/classic_steps.json");

/// LibreLane metrics worth keeping under `FlowMetrics::extra` (signoff counts and sizes the
/// well-known keys do not cover). Everything else stays in LibreLane's own `metrics.json`.
const EXTRA_METRICS: &[&str] = &[
    "design__instance__count",
    "design__die__area",
    "design__core__area",
    "timing__setup_vio__count",
    "timing__hold_vio__count",
    "design__max_slew_violation__count",
    "design__max_cap_violation__count",
    "design__max_fanout_violation__count",
    "magic__drc_error__count",
    "klayout__drc_error__count",
    "design__lvs_error__count",
    "design__xor_difference__count",
    "design__lint_error__count",
    "design__lint_warning__count",
    "design__inferred_latch__count",
    "flow__warnings__count",
    "flow__errors__count",
];

/// The steps of LibreLane's Classic flow in order, as LibreLane 3.1 lists them. Ids that occur
/// more than once carry LibreLane's own `-1`, `-2` suffix (`OpenROAD.STAMidPNR-1`). `optional`
/// means a `RUN_*` variable can switch the step off, which is also what `--skip` accepts.
///
/// Needs no tools and no PDK. A test compares it with the real flow when LibreLane is
/// available (`cargo test -p indie-flow -- --ignored`).
pub fn classic_steps() -> Vec<StepInfo> {
    #[derive(serde::Deserialize)]
    struct Listing {
        steps: Vec<StepInfo>,
    }
    serde_json::from_str::<Listing>(CLASSIC_STEPS_JSON)
        .expect("shim/data/classic_steps.json is valid (checked by a test)")
        .steps
}

/// Resolves what the user typed for `--from`, `--to` or `--skip` to a step id. Accepts the exact
/// id in any case (`openroad.cts`) and the part after the dot when it is unambiguous (`cts`).
pub fn resolve_step_id(steps: &[StepInfo], input: &str) -> Result<String> {
    let want = input.trim().to_ascii_lowercase();
    if let Some(s) = steps.iter().find(|s| s.id.to_ascii_lowercase() == want) {
        return Ok(s.id.clone());
    }
    let short: Vec<&StepInfo> = steps
        .iter()
        .filter(|s| {
            s.id.rsplit_once('.')
                .is_some_and(|(_, tail)| tail.to_ascii_lowercase() == want)
        })
        .collect();
    match short.as_slice() {
        [one] => Ok(one.id.clone()),
        [] => {
            let near: Vec<&str> = steps
                .iter()
                .filter(|s| s.id.to_ascii_lowercase().contains(&want))
                .map(|s| s.id.as_str())
                .take(6)
                .collect();
            if near.is_empty() {
                bail!(
                    "'{input}' is not a step of the LibreLane flow (see `indie flow --list-steps`)"
                )
            } else {
                bail!(
                    "'{input}' is not a step of the LibreLane flow; did you mean {}?",
                    near.join(", ")
                )
            }
        }
        many => bail!(
            "'{input}' matches several steps ({}); use the full id",
            many.iter()
                .map(|s| s.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

// ------------------------------------------------------------------------------ the config

/// The LibreLane configuration for a run: what `indie.toml` says (top, sources, clock) plus the
/// `[flow.config]` passthrough, which wins over the derived values so the user can override
/// anything. Paths are Linux paths. The file is written to `<run dir>/config.json`; it is a
/// plain LibreLane config and can be run by hand (ADR-003, see `reproduce.txt`).
pub fn librelane_config(cfg: &FlowConfig, wd: &WorkdirHandle) -> Result<Map<String, Value>> {
    let linux = |p: &Path| -> Result<Value> {
        wd.host_to_linux(p).map(Value::String).ok_or_else(|| {
            anyhow!(
                "{} is outside the project ({}), so the Linux tools cannot see it",
                p.display(),
                wd.host_root.display()
            )
        })
    };
    let mut c = Map::new();
    c.insert("meta".into(), json!({ "version": 2 }));
    c.insert("DESIGN_NAME".into(), json!(cfg.design.top));
    let sources = cfg
        .design
        .sources
        .iter()
        .map(|p| linux(p.as_path()))
        .collect::<Result<Vec<_>>>()?;
    c.insert("VERILOG_FILES".into(), Value::Array(sources));
    if !cfg.design.include_dirs.is_empty() {
        let dirs = cfg
            .design
            .include_dirs
            .iter()
            .map(|p| linux(p.as_path()))
            .collect::<Result<Vec<_>>>()?;
        c.insert("VERILOG_INCLUDE_DIRS".into(), Value::Array(dirs));
    }
    c.insert("CLOCK_PORT".into(), json!(cfg.design.clock_port));
    c.insert("CLOCK_PERIOD".into(), json!(cfg.design.clock_period_ns));
    // LibreLane skips KLayout DRC on gf180mcuD unless it is given the PDK's deck, and the deck checks almost
    // nothing unless its FEOL and BEOL rule groups are turned on. The metal stack is gf180mcuD's (5 layers, 11K top).
    if cfg.pdk == "gf180mcuD" {
        c.insert(
            "KLAYOUT_DRC_RUNSET".into(),
            json!("pdk_dir::libs.tech/klayout/tech/drc/gf180mcu.drc"),
        );
        c.insert(
            "KLAYOUT_DRC_DEFINES".into(),
            json!({"feol": "true", "beol": "true", "offgrid": "true", "run_mode": "deep", "metal_level": "5LM", "metal_top": "11K"}),
        );
    }
    for (k, v) in &cfg.engine_config {
        c.insert(k.clone(), v.clone());
    }
    Ok(c)
}

/// The request the shim reads (`shim/README.md`).
fn shim_request(
    req: &FlowRequest,
    root: &str,
    pdk_root: &str,
    run_dir: &str,
    resume: Option<&str>,
) -> Value {
    json!({
        "version": PROTOCOL_VERSION,
        "flow": "Classic",
        "config": format!("{run_dir}/config.json"),
        "design_dir": root,
        "pdk": req.config.pdk,
        "pdk_root": pdk_root,
        "std_cell_lib": req.config.std_cell_lib,
        "run_dir": run_dir,
        "from": req.from_step,
        "to": req.to_step,
        "skip": req.skip,
        "resume_from": resume,
        "audit_checkpoint": req.audit_checkpoint,
    })
}

/// Text for `reproduce.txt`: how to run the same configuration with LibreLane's own CLI.
fn reproduce_text(req: &FlowRequest, root: &str, pdk_root: &str, run_dir: &str) -> String {
    format!(
        "# This run was started by `indie flow` through the shim in shim/.\n\
         # config.json is a plain LibreLane configuration. To run it by hand inside the same\n\
         # Linux environment (engine container, WSL distro), from the project directory:\n\
         #\n\
         #   cd {root}\n\
         #   librelane --manual-pdk --pdk-root {pdk_root} --pdk {pdk} --scl {scl} \\\n\
         #       --run-tag by-hand {run_dir}/config.json\n\
         #\n\
         # The steps, in order, are listed by `indie flow --list-steps`.\n",
        pdk = req.config.pdk,
        scl = req.config.std_cell_lib,
    )
}

// ------------------------------------------------------------------------------- the runner

/// What the shim is started with.
pub struct ShimLaunch {
    /// `KEY=VALUE` for the shim (`PDK_ROOT`). Passed with `env`, because neither `wsl.exe -e`
    /// nor `docker run` forwards the host environment.
    pub env: Vec<(String, String)>,
    /// Linux path of `run_librelane.py`.
    pub script: String,
    /// Linux path of `request.json`.
    pub request: String,
    /// The project directory on the host (the process working directory).
    pub cwd: PathBuf,
}

/// How the shim is started. [`ToolchainRunner`] does it through `indie-exec`; tests use a
/// scripted runner that replays the shim's output.
pub trait ShimRunner: Send + Sync {
    /// Which backend runs the shim (`docker:<image>`, `wsl:<distro>`, `native`).
    fn describe(&self) -> Result<String>;

    /// Runs the shim to completion. `sink` gets every output line while it runs.
    fn run(&self, launch: &ShimLaunch, cancel: &CancelToken, sink: LineSink<'_>) -> Result<Output>;

    /// The memory the backend has (for the RAM guard). `None` when it cannot be read.
    fn memory_limit(&self) -> Option<MemLimit> {
        None
    }
}

/// Runs the shim in the backend where `librelane` resolves (`[backends] librelane = ...` pins
/// one; `auto` tries native Linux, WSL, then Docker). The shim runs as
/// `env KEY=VALUE python3 <script> --request <file>` in that backend.
pub struct ToolchainRunner {
    toolchain: Arc<Toolchain>,
}

impl ToolchainRunner {
    pub fn new(toolchain: Arc<Toolchain>) -> Self {
        Self { toolchain }
    }

    fn librelane(&self) -> Result<ResolvedTool> {
        self.toolchain.resolve("librelane").context(
            "LibreLane is not available in any backend (the flow needs the engine image, a WSL distro with LibreLane, or a Linux install)",
        )
    }
}

impl ShimRunner for ToolchainRunner {
    fn describe(&self) -> Result<String> {
        Ok(self.librelane()?.backend.label())
    }

    fn run(&self, launch: &ShimLaunch, cancel: &CancelToken, sink: LineSink<'_>) -> Result<Output> {
        let ll = self.librelane()?;
        let tool = ResolvedTool {
            name: "python3".into(),
            program: "/usr/bin/env".into(),
            backend: ll.backend.clone(),
        };
        let mut args: Vec<Arg> = launch
            .env
            .iter()
            .map(|(k, v)| Arg::Lit(format!("{k}={v}")))
            .collect();
        args.extend([
            Arg::Lit("python3".into()),
            Arg::Lit(launch.script.clone()),
            Arg::Lit("--request".into()),
            Arg::Lit(launch.request.clone()),
        ]);
        tool.run(&args, &launch.cwd, None, cancel, sink)
            .map_err(|e| anyhow!("{e}"))
    }

    fn memory_limit(&self) -> Option<MemLimit> {
        backend_memory_limit(&self.librelane().ok()?.backend)
    }
}

/// The memory a backend has: `/proc/meminfo` read inside it, plus `.wslconfig` for WSL. Shared
/// with the ORFS flow (6B).
pub(crate) fn backend_memory_limit(backend: &Arc<dyn indie_exec::Backend>) -> Option<MemLimit> {
    let cat = ResolvedTool {
        name: "cat".into(),
        program: "/bin/cat".into(),
        backend: backend.clone(),
    };
    let out = cat
        .run(
            &[Arg::Lit("/proc/meminfo".into())],
            &std::env::temp_dir(),
            Some(Duration::from_secs(60)),
            &CancelToken::new(),
            &|_, _| {},
        )
        .ok()?;
    let total_mb = ram::parse_meminfo(&out.stdout)?;
    let label = backend.label();
    let wslconfig_mb = if label.starts_with("wsl") {
        read_wslconfig_memory()
    } else {
        None
    };
    Some(MemLimit {
        total_mb,
        source: ram::MemSource::Meminfo,
        backend: label,
        wslconfig_mb,
    })
}

fn read_wslconfig_memory() -> Option<u64> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    let text = std::fs::read_to_string(PathBuf::from(home).join(".wslconfig")).ok()?;
    ram::parse_wslconfig_memory(&text)
}

// --------------------------------------------------------------------------------- the flow

pub struct LibreLaneFlow {
    runner: Arc<dyn ShimRunner>,
    workdir: Arc<dyn LinuxWorkdir>,
}

impl LibreLaneFlow {
    pub fn new(runner: Arc<dyn ShimRunner>, workdir: Arc<dyn LinuxWorkdir>) -> Self {
        Self { runner, workdir }
    }

    /// The usual setup: the shim runs in the toolchain's backend.
    pub fn with_toolchain(toolchain: Arc<Toolchain>, workdir: Arc<dyn LinuxWorkdir>) -> Self {
        Self::new(Arc::new(ToolchainRunner::new(toolchain)), workdir)
    }

    /// The backend the flow will run in.
    pub fn backend_label(&self) -> Result<String> {
        self.runner.describe()
    }

    /// The RAM guard for a request: the estimate for this PDK and design against what the
    /// backend has. It only advises; it never stops a run.
    pub fn ram_assessment(&self, cfg: &FlowConfig) -> RamAssessment {
        let design = ram::DesignSize::from_files(&cfg.design.sources);
        let estimate = ram::estimate(&cfg.pdk, cfg.pdk_class, design);
        ram::assess(estimate, self.runner.memory_limit())
    }
}

/// Refuses what LibreLane must not run (CLAUDE.md rule 5): Learning PDKs belong to ORFS.
pub fn check_runnable(cfg: &FlowConfig) -> Result<()> {
    if cfg.engine != EngineKind::Librelane {
        bail!(
            "the LibreLane flow was asked to run a project whose engine is {}",
            cfg.engine.id()
        );
    }
    if !cfg.pdk_class.is_manufacturable() {
        bail!(
            "{} is a learning PDK ({}). LibreLane runs only the fabrication PDKs; learning PDKs use the OpenROAD-flow-scripts flow",
            cfg.pdk,
            cfg.pdk_class.banner().unwrap_or("predictive PDK")
        );
    }
    Ok(())
}

impl Flow for LibreLaneFlow {
    fn id(&self) -> &str {
        "librelane"
    }

    fn steps(&self, _cfg: &FlowConfig) -> Vec<StepInfo> {
        classic_steps()
    }

    fn run(
        &self,
        req: FlowRequest,
        events: FlowSink<'_>,
        cancel: &CancelToken,
    ) -> Result<FlowResult> {
        check_runnable(&req.config)?;
        let steps = self.steps(&req.config);
        if req.recipe.is_some() {
            anyhow::ensure!(
                req.from_step.is_none()
                    && req.resume_from.is_none()
                    && req.skip.is_empty()
                    && !req.audit_checkpoint,
                "custom recipes must start from a clean state with all configured steps"
            );
        } else {
            plan_steps(&steps, &req).map_err(|e| anyhow!("{e}"))?;
        }
        let paths = req.config.pdk_paths.clone().ok_or_else(|| {
            anyhow!(
                "the {} PDK is not installed in the Linux backend (`indie pdk install {}`)",
                req.config.pdk,
                req.config.pdk
            )
        })?;
        let wd = &req.workdir;
        let to_linux = |p: &Path, what: &str| -> Result<String> {
            wd.host_to_linux(p)
                .ok_or_else(|| anyhow!("{what} {} is outside the project", p.display()))
        };
        let root = match wd.linux_root.trim_end_matches('/') {
            "" => "/".to_string(),
            r => r.to_string(),
        };
        let run_linux = to_linux(&req.run_dir, "the run directory")?;
        let resume_linux = match &req.resume_from {
            Some(p) => Some(to_linux(p, "the earlier run")?),
            None => None,
        };

        // The inputs of the run, written to the run directory on the host.
        std::fs::create_dir_all(&req.run_dir)
            .with_context(|| format!("creating {}", req.run_dir.display()))?;
        let config = librelane_config(&req.config, wd)?;
        write_json(&req.run_dir.join("config.json"), &Value::Object(config))?;
        let mut request = shim_request(
            &req,
            &root,
            &paths.root,
            &run_linux,
            resume_linux.as_deref(),
        );
        if let Some(recipe) = &req.recipe {
            let plugin = recipe.plugin.as_ref().map(|plugin| -> Result<Value> {
                Ok(json!({"path": to_linux(&plugin.path, "the approved plugin")?, "sha256": plugin.sha256}))
            }).transpose()?;
            request["recipe"] = json!({"substitutions":recipe.substitutions, "plugin":plugin});
        }
        write_json(&req.run_dir.join("request.json"), &request)?;
        std::fs::write(
            req.run_dir.join("reproduce.txt"),
            reproduce_text(&req, &root, &paths.root, &run_linux),
        )
        .context("writing reproduce.txt")?;
        stage_shim(&req.run_dir)?;

        // A copying workdir (the WSL mirror) must receive what was just written, and the
        // earlier run the shim resumes from.
        let rel = |p: &Path| {
            p.strip_prefix(&wd.host_root)
                .map(Path::to_path_buf)
                .unwrap_or_default()
        };
        let run_rel = rel(&req.run_dir);
        let mut inputs = vec![run_rel.clone()];
        inputs.extend(req.resume_from.as_deref().map(rel));
        self.workdir
            .push(wd, &inputs, cancel)
            .context("copying the run inputs into the Linux workdir")?;

        let launch = ShimLaunch {
            env: paths.env(),
            script: format!("{run_linux}/shim/run_librelane.py"),
            request: format!("{run_linux}/request.json"),
            cwd: wd.host_root.clone(),
        };

        let handler = Handler::new(&req, &steps, events);
        let output = self
            .runner
            .run(&launch, cancel, &|stream, line| handler.line(stream, line))
            .context("starting the LibreLane shim")?;

        // The results of the steps that ran reach the host even after a failure or a cancel.
        let sync = self.workdir.sync_back(wd, &[run_rel]);
        handler.finish(&output, cancel.is_cancelled(), sync.err())
    }
}

fn write_json(path: &Path, v: &Value) -> Result<()> {
    std::fs::write(path, serde_json::to_string_pretty(v)? + "\n")
        .with_context(|| format!("writing {}", path.display()))
}

/// Writes the shim into `<run dir>/shim/` (LF line endings whatever the checkout used).
pub fn stage_shim(run_dir: &Path) -> Result<()> {
    for (rel, text) in SHIM_FILES {
        let path = run_dir.join("shim").join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, text.replace("\r\n", "\n"))
            .with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(())
}

// ------------------------------------------------------------------------ mapping the events

/// LibreLane's raw metrics to [`FlowMetrics`]: the table, the pre-floorplan area fallback and a
/// few extras. Unset keys stay unset.
pub fn map_raw_metrics(raw: &Map<String, Value>) -> FlowMetrics {
    let mut m = FlowMetrics::from_flat(raw, LIBRELANE_METRICS);
    if m.area_um2.is_none()
        && let Some(a) = raw.get("design__instance__area").and_then(Value::as_f64)
    {
        // Before the floorplan only the total exists, and then it is the cell area.
        m.area_um2 = Some(a);
    }
    for k in EXTRA_METRICS {
        if let Some(v) = raw.get(*k).filter(|v| v.is_number()) {
            m.extra.insert((*k).to_string(), v.clone());
        }
    }
    m
}

/// What changed from `prev` to `now`.
fn metrics_delta(now: &FlowMetrics, prev: &FlowMetrics) -> FlowMetrics {
    let mut d = FlowMetrics::default();
    for k in KEYS {
        if let Some(v) = now.get(k)
            && prev.get(k) != Some(v)
        {
            d.set(k, v);
        }
    }
    for (k, v) in &now.extra {
        if prev.extra.get(k) != Some(v) {
            d.extra.insert(k.clone(), v.clone());
        }
    }
    d
}

struct HState {
    builder: ResultBuilder,
    log: Option<std::fs::File>,
    run_dir: PathBuf,
    steps: Vec<String>,
    /// Steps that have a `StepFinished` in the stream.
    closed: HashSet<String>,
    current: Option<String>,
    last_step: Option<String>,
    /// LibreLane's metrics so far, under its own names.
    raw: Map<String, Value>,
    mapped: FlowMetrics,
    started: bool,
    /// The shim's `FlowFinished`, held back until the run directory is synced.
    held_finish: Option<(bool, bool, String)>,
    stderr_tail: VecDeque<String>,
    protocol_errors: Vec<String>,
}

/// Turns the shim's output lines into forwarded events and the final result. Lines arrive on
/// two reader threads, so the state sits behind a lock; the lock is also held while an event is
/// forwarded, which keeps the order the shim wrote.
struct Handler<'a> {
    sink: FlowSink<'a>,
    workdir: WorkdirHandle,
    state: Mutex<HState>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

const STDERR_TAIL: usize = 30;

impl<'a> Handler<'a> {
    fn new(req: &FlowRequest, steps: &[StepInfo], sink: FlowSink<'a>) -> Self {
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(req.run_dir.join("log.txt"))
            .ok();
        Self {
            sink,
            workdir: req.workdir.clone(),
            state: Mutex::new(HState {
                builder: ResultBuilder::new("librelane", &req.config.pdk, req.run_dir.clone()),
                log,
                run_dir: req.run_dir.clone(),
                steps: steps.iter().map(|s| s.id.clone()).collect(),
                closed: HashSet::new(),
                current: None,
                last_step: None,
                raw: Map::new(),
                mapped: FlowMetrics::default(),
                started: false,
                held_finish: None,
                stderr_tail: VecDeque::new(),
                protocol_errors: Vec::new(),
            }),
        }
    }

    /// One line of the shim's output (called from the reader threads).
    fn line(&self, stream: Stream, line: &str) {
        let mut st = lock(&self.state);
        match stream {
            Stream::Stdout => match FlowEvent::parse_line(line) {
                Ok(Some(ev)) => self.event(&mut st, ev),
                Ok(None) => {
                    // Not an event. The shim claims stdout, so this is unusual: keep it.
                    write_log(&mut st, line);
                    if let Some(id) = st.current.clone() {
                        let line = line.to_string();
                        self.emit(&mut st, FlowEvent::StepLog { id, line });
                    }
                }
                Err(e) => {
                    // Protocol drift is loud: recorded, shown in the summary, never swallowed.
                    let msg = format!("{e:#}");
                    write_log(&mut st, &format!("[shim protocol error] {msg}"));
                    st.protocol_errors.push(msg);
                }
            },
            Stream::Stderr => {
                write_log(&mut st, &format!("[shim] {line}"));
                if st.stderr_tail.len() == STDERR_TAIL {
                    st.stderr_tail.pop_front();
                }
                st.stderr_tail.push_back(line.to_string());
            }
        }
    }

    fn emit(&self, st: &mut HState, ev: FlowEvent) {
        st.builder.observe(&ev);
        (self.sink)(&ev);
    }

    fn event(&self, st: &mut HState, ev: FlowEvent) {
        match ev {
            FlowEvent::FlowStarted { steps, .. } => {
                st.started = true;
                st.steps = steps.iter().map(|s| s.id.clone()).collect();
                let run_dir = st.run_dir.clone();
                self.emit(
                    st,
                    FlowEvent::FlowStarted {
                        flow: "librelane".into(),
                        run_dir,
                        steps,
                    },
                );
            }
            FlowEvent::StepStarted { id } => {
                st.current = Some(id.clone());
                st.last_step = Some(id.clone());
                self.emit(st, FlowEvent::StepStarted { id });
            }
            FlowEvent::StepLog { id, line } => {
                write_log(st, &format!("[{id}] {line}"));
                self.emit(st, FlowEvent::StepLog { id, line });
            }
            FlowEvent::StepFinished {
                id,
                state,
                duration_ms,
                metrics,
            } => {
                // The shim sends LibreLane's raw metrics (only what changed) under `extra`.
                for (k, v) in metrics.extra {
                    st.raw.insert(k, v);
                }
                let now = map_raw_metrics(&st.raw);
                let delta = metrics_delta(&now, &st.mapped);
                st.mapped = now;
                st.closed.insert(id.clone());
                if st.current.as_deref() == Some(id.as_str()) {
                    st.current = None;
                }
                st.last_step = Some(id.clone());
                self.emit(
                    st,
                    FlowEvent::StepFinished {
                        id,
                        state,
                        duration_ms,
                        metrics: delta,
                    },
                );
            }
            FlowEvent::Diagnostic { id, mut diagnostic } => {
                // Paths in the shim's events are Linux paths; one outside the workdir is
                // dropped from the diagnostic, the message stays.
                if let Some(f) = diagnostic.file.take() {
                    diagnostic.file = self.workdir.linux_to_host(&f.to_string_lossy());
                }
                if diagnostic.severity == Severity::Error {
                    write_log(st, &format!("[{id}] error: {}", diagnostic.message));
                }
                self.emit(st, FlowEvent::Diagnostic { id, diagnostic });
            }
            FlowEvent::Artifact { id, kind, path } => {
                // An artifact the host cannot reach is dropped.
                if let Some(path) = self.workdir.linux_to_host(&path.to_string_lossy()) {
                    self.emit(st, FlowEvent::Artifact { id, kind, path });
                }
            }
            FlowEvent::FlowFinished {
                ok,
                cancelled,
                summary,
            } => st.held_finish = Some((ok, cancelled, summary)),
        }
    }

    /// After the shim exited and the run directory was synced: end the stream properly and
    /// build the result.
    fn finish(
        self,
        output: &Output,
        cancel_requested: bool,
        sync_error: Option<anyhow::Error>,
    ) -> Result<FlowResult> {
        let mut st = lock(&self.state);
        let cancelled = cancel_requested || output.cancelled;
        let stderr_tail = st
            .stderr_tail
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");

        if !st.started {
            if !cancelled {
                let mut msg = format!(
                    "the LibreLane shim produced no events (exit code {:?})",
                    output.exit_code
                );
                if !stderr_tail.is_empty() {
                    msg.push_str(&format!(":\n{stderr_tail}"));
                }
                bail!(msg);
            }
            // Cancelled before the shim said anything: still give the client a whole stream.
            let run_dir = st.run_dir.clone();
            let steps = classic_steps();
            st.steps = steps.iter().map(|s| s.id.clone()).collect();
            self.emit(
                &mut st,
                FlowEvent::FlowStarted {
                    flow: "librelane".into(),
                    run_dir,
                    steps,
                },
            );
            st.started = true;
        }

        let open = st.current.take();
        let (ok, was_cancelled, mut summary) = match st.held_finish.take() {
            Some((ok, c, s)) if !cancelled => (ok, c, s),
            Some((_, _, s)) => (false, true, format!("cancelled ({s})")),
            None if cancelled => (false, true, "cancelled".to_string()),
            None => {
                // The shim died: say where, with the last thing it wrote to stderr.
                let mut s = format!(
                    "the shim exited with code {:?} before the flow finished",
                    output.exit_code
                );
                if let Some(id) = &open {
                    s.push_str(&format!(" (during {id})"));
                }
                if let Some(last) = stderr_tail.lines().last() {
                    s.push_str(&format!(": {last}"));
                }
                (false, false, s)
            }
        };

        // Steps that never got a `StepFinished` (the run was cancelled or the shim died).
        let pending: Vec<String> = st
            .steps
            .iter()
            .filter(|s| !st.closed.contains(*s))
            .cloned()
            .collect();
        for id in pending {
            st.closed.insert(id.clone());
            self.emit(
                &mut st,
                FlowEvent::StepFinished {
                    id,
                    state: StepState::Skipped,
                    duration_ms: 0,
                    metrics: FlowMetrics::default(),
                },
            );
        }

        let mut problems = String::new();
        if let Some(e) = sync_error {
            problems.push_str(&format!(
                "; could not copy the run directory back to the project: {e:#}"
            ));
        }
        if let Some(first) = st.protocol_errors.first() {
            problems.push_str(&format!(
                "; {} shim line(s) were not understood (first: {first})",
                st.protocol_errors.len()
            ));
        }

        // LibreLane's own metrics file, now that the run directory is on the host.
        let metrics_file = st.run_dir.join("final").join("metrics.json");
        if metrics_file.is_file() {
            let id = st
                .last_step
                .clone()
                .unwrap_or_else(|| "librelane".to_string());
            self.emit(
                &mut st,
                FlowEvent::Artifact {
                    id,
                    kind: artifact_kind::METRICS.into(),
                    path: metrics_file,
                },
            );
        }

        summary.push_str(&problems);
        let ok = ok && problems.is_empty();
        self.emit(
            &mut st,
            FlowEvent::FlowFinished {
                ok,
                cancelled: was_cancelled,
                summary,
            },
        );
        let builder = std::mem::replace(
            &mut st.builder,
            ResultBuilder::new("librelane", "", PathBuf::new()),
        );
        Ok(builder.build())
    }
}

/// The diagnostic that explains a failed run: the first error, which for a failed step carries
/// the excerpt of the step's log.
pub fn failure_diagnostic(result: &FlowResult) -> Option<&Diagnostic> {
    result
        .diagnostics
        .iter()
        .find(|d| d.severity == Severity::Error)
}

fn write_log(st: &mut HState, line: &str) {
    if let Some(f) = st.log.as_mut() {
        let _ = writeln!(f, "{line}");
    }
}
