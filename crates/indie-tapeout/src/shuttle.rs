//! The `Shuttle` trait and the types the three shuttles share (decisions: docs/status/8B-shuttles.md).
//!
//! A shuttle brings its own flow harness and its own precheck: we run those, in the Linux
//! backend, as argument vectors (no shell), and never reimplement them (CLAUDE.md rule 1).
//! Every fact about a shuttle is a [`Fact`] that says whether it was confirmed against the
//! live docs on the date in `docs/status/8B-shuttles.md`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use indie_exec::Arg;
use indie_signoff::{Check, CheckKind, CheckStatus};
use serde::Serialize;

use crate::tools::ToolSpec;

/// A statement about a shuttle. `confirmed: false` means "verify against the current docs".
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Fact {
    pub text: &'static str,
    pub confirmed: bool,
    pub source: &'static str,
}

pub const fn fact(text: &'static str, confirmed: bool, source: &'static str) -> Fact {
    Fact {
        text,
        confirmed,
        source,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ChecklistItem {
    pub id: &'static str,
    pub text: String,
}

pub fn item(id: &'static str, text: impl Into<String>) -> ChecklistItem {
    ChecklistItem {
        id,
        text: text.into(),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Checklist {
    pub shuttle: &'static str,
    pub title: &'static str,
    pub licence: Fact,
    pub items: Vec<ChecklistItem>,
    pub facts: Vec<Fact>,
}

impl Checklist {
    pub fn to_markdown(&self) -> String {
        let mut s = format!(
            "# Submission checklist: {}\n\nNothing has been submitted. These are the steps left for you.\n\n",
            self.title
        );
        s.push_str(&format!(
            "## Licence\n\n{}\n\n## To do\n\n",
            fact_line(&self.licence)
        ));
        for i in &self.items {
            s.push_str(&format!("- [ ] **{}**: {}\n", i.id, i.text));
        }
        s.push_str("\n## Facts about this shuttle\n\n");
        for f in &self.facts {
            s.push_str(&format!("- {}\n", fact_line(f)));
        }
        s
    }
}

pub fn fact_line(f: &Fact) -> String {
    if f.confirmed {
        format!("{} (source: {})", f.text, f.source)
    } else {
        format!(
            "{} NOT CONFIRMED: verify against the current docs ({}).",
            f.text, f.source
        )
    }
}

/// One command in the Linux backend: `/usr/bin/env <args...>`. `Arg::Path` values are host
/// paths that the backend translates. `cwd` is a host path.
#[derive(Debug, Clone)]
pub struct ToolStep {
    pub label: String,
    pub args: Vec<Arg>,
    pub cwd: PathBuf,
}

#[derive(Debug, Clone)]
pub struct StepOutput {
    pub code: Option<i32>,
    /// The last lines of stdout and stderr, for the message of a failed step.
    pub tail: String,
}

impl StepOutput {
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }
}

/// What the shuttles need from the machine. The CLI implements it with the real backends; the
/// tests use a recording fake, so no test needs Docker or the network.
pub trait Env {
    fn run(&self, step: &ToolStep) -> Result<StepOutput>;
    /// A verified copy of a pinned tool on the host (inside the project).
    fn tool_dir(&self, spec: &ToolSpec) -> Result<PathBuf>;
    /// The PDK root as the Linux backend sees it (`/foss/pdks`, ...).
    fn pdk_root(&self) -> Result<String>;
    /// Runs `indie flow` for the project and returns the run directory.
    fn run_indie_flow(&self) -> Result<PathBuf>;
}

/// What the shuttle needs to know about the project.
#[derive(Debug, Clone)]
pub struct Ctx {
    pub project_root: PathBuf,
    pub top: String,
    /// Catalogue name (`sky130A`, `ihp-sg13g2`, `gf180mcuD`).
    pub pdk: String,
    /// wafer.space slot (`1x1`, `0p5x1`, `1x0p5`, `0p5x0p5`); ignored by other shuttles.
    pub slot: String,
}

/// How the shuttle's flow runs.
#[derive(Debug)]
pub enum FlowPlan {
    /// The project's own `indie flow` (LibreLane through indie-flow).
    IndieFlow,
    /// The shuttle's own harness: `files` are written first (relative to the project), then the
    /// `steps` run in the Linux backend.
    Harness {
        files: Vec<(PathBuf, String)>,
        steps: Vec<ToolStep>,
    },
}

/// A file that goes in the package. `required` entries make the package fail when missing.
#[derive(Debug, Clone)]
pub struct Entry {
    pub zip_path: String,
    pub source: Source,
    pub required: bool,
}

#[derive(Debug, Clone)]
pub enum Source {
    File(PathBuf),
    /// Every file below the directory, under `zip_path/`.
    Dir(PathBuf),
    Bytes(Vec<u8>),
}

pub fn file(zip: impl Into<String>, p: PathBuf, required: bool) -> Entry {
    Entry {
        zip_path: zip.into(),
        source: Source::File(p),
        required,
    }
}

pub fn dir(zip: impl Into<String>, p: PathBuf, required: bool) -> Entry {
    Entry {
        zip_path: zip.into(),
        source: Source::Dir(p),
        required,
    }
}

pub trait Shuttle: Sync {
    fn id(&self) -> &'static str;
    fn title(&self) -> &'static str;
    /// Catalogue names of the PDKs this shuttle accepts.
    fn supported_pdks(&self) -> &'static [&'static str];
    /// The `indie new` template for a PDK, if the shuttle has one.
    fn template(&self, pdk: &str) -> Option<&'static str>;
    /// The shuttle's flow for this project. May fetch the shuttle's pinned tools.
    fn wrap(&self, ctx: &Ctx, env: &dyn Env) -> Result<FlowPlan>;
    /// Where the LibreLane run of the shuttle's flow ends up.
    fn run_dir(&self, ctx: &Ctx) -> Result<PathBuf>;
    /// The shuttle's own precheck, run in the Linux backend. Never "passes" when it could not
    /// run: that is a `NotRun`.
    fn precheck(&self, ctx: &Ctx, run_dir: &Path, env: &dyn Env) -> Check;
    /// What the package holds besides the files every package has ([`common_entries`]).
    fn entries(&self, ctx: &Ctx, run_dir: &Path) -> Vec<Entry>;
    fn checklist(&self) -> Checklist;
}

pub fn all() -> [&'static dyn Shuttle; 3] {
    [
        &crate::tinytapeout::TinyTapeout,
        &crate::waferspace::WaferSpaceGf180,
        &crate::ihp::Ihp,
    ]
}

pub fn by_id(id: &str) -> Result<&'static dyn Shuttle> {
    all().into_iter().find(|s| s.id() == id).ok_or_else(|| {
        let ids: Vec<_> = all().iter().map(|s| s.id()).collect();
        anyhow::anyhow!("unknown shuttle '{id}' (available: {})", ids.join(", "))
    })
}

/// The files every package has, whatever the shuttle.
pub fn common_entries(ctx: &Ctx, run_dir: &Path) -> Vec<Entry> {
    let fin = run_dir.join("final");
    let top = &ctx.top;
    vec![
        file(
            format!("layout/{top}.gds"),
            fin.join("gds").join(format!("{top}.gds")),
            true,
        ),
        file(
            format!("layout/{top}.lef"),
            fin.join("lef").join(format!("{top}.lef")),
            true,
        ),
        file(
            format!("netlist/{top}.nl.v"),
            fin.join("nl").join(format!("{top}.nl.v")),
            true,
        ),
        file(
            format!("netlist/{top}.pnl.v"),
            fin.join("pnl").join(format!("{top}.pnl.v")),
            false,
        ),
        file("reports/metrics.json", fin.join("metrics.json"), true),
        file(
            format!("reports/{top}.sdc"),
            fin.join("sdc").join(format!("{top}.sdc")),
            false,
        ),
        dir("reports/spef", fin.join("spef"), false),
        file("reproduce.txt", run_dir.join("reproduce.txt"), false),
        file("config.json", run_dir.join("config.json"), false),
    ]
}

/// The names the pipeline always adds (`indie_tapeout::pipeline`).
pub const GENERATED: [&str; 5] = [
    "signoff.html",
    "signoff.json",
    "precheck.json",
    "README.md",
    "CHECKLIST.md",
];

/// `PDK_ROOT`, `PDK` and a `PATH` that finds the tools of the IIC-OSIC-TOOLS image as well as
/// the engine image's launchers (directories that do not exist are harmless).
pub fn base_env(pdk_root: &str, pdk: &str) -> Vec<Arg> {
    vec![
        Arg::Lit(format!("PDK_ROOT={pdk_root}")),
        Arg::Lit(format!("PDK={pdk}")),
        Arg::Lit(
            "PATH=/opt/indie/solvers/bin:/foss/tools/openroad-librelane/bin:/foss/tools/bin:/foss/tools/yosys/bin:/foss/tools/klayout:/foss/tools/sak:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
                .into(),
        ),
    ]
}

/// Where the Python packages of one requirements file are installed (inside the project, which
/// is what Docker mounts). One directory per requirements file (`tt`, `precheck`): they pin
/// different versions of the same packages, and `pip --target` keeps whichever came first.
pub fn pydeps_dir(project_root: &Path, requirements: &Path) -> PathBuf {
    let tag = requirements
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "tools".into());
    project_root
        .join(".indie")
        .join("tapeout")
        .join("pydeps")
        .join(tag)
}

/// `pip install --target` of a requirements file, once. Needs the network on the first run.
pub fn ensure_pydeps(ctx: &Ctx, env: &dyn Env, requirements: &Path) -> Result<PathBuf> {
    let target = pydeps_dir(&ctx.project_root, requirements);
    let marker = target.join(".indie-installed");
    let key = requirements.to_string_lossy().into_owned();
    if std::fs::read_to_string(&marker).is_ok_and(|m| m.lines().any(|l| l == key)) {
        return Ok(target);
    }
    let step = ToolStep {
        label: "install the shuttle tools' Python packages".into(),
        args: vec![
            Arg::Lit("python3".into()),
            Arg::Lit("-m".into()),
            Arg::Lit("pip".into()),
            Arg::Lit("install".into()),
            Arg::Lit("--quiet".into()),
            Arg::Lit("--timeout".into()),
            Arg::Lit("120".into()),
            Arg::Lit("--retries".into()),
            Arg::Lit("5".into()),
            Arg::Lit("--target".into()),
            Arg::Path(target.clone()),
            Arg::Lit("-r".into()),
            Arg::Path(requirements.to_path_buf()),
        ],
        cwd: ctx.project_root.clone(),
    };
    let out = env.run(&step)?;
    if !out.ok() {
        bail!("{} failed: {}", step.label, out.tail);
    }
    std::fs::create_dir_all(&target)?;
    let mut prev = std::fs::read_to_string(&marker).unwrap_or_default();
    prev.push_str(&format!("{key}\n"));
    std::fs::write(&marker, prev).context("writing the pip marker")?;
    Ok(target)
}

/// A `Precheck` check from a finished step.
pub fn precheck_check(out: &StepOutput, passed: &str) -> Check {
    let (status, summary) = if out.ok() {
        (CheckStatus::Pass, passed.to_string())
    } else {
        (
            CheckStatus::Fail,
            format!(
                "the shuttle precheck failed (exit {:?}): {}",
                out.code, out.tail
            ),
        )
    };
    Check::new(CheckKind::Precheck, status, summary)
}

pub fn not_run(why: impl std::fmt::Display) -> Check {
    Check::new(
        CheckKind::Precheck,
        CheckStatus::NotRun,
        format!("the shuttle precheck did not run: {why}"),
    )
}

/// The newest directory below `base` (names are timestamps).
pub fn newest_subdir(base: &Path) -> Result<PathBuf> {
    let mut names: Vec<_> = std::fs::read_dir(base)
        .with_context(|| format!("reading {}", base.display()))?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name())
        .collect();
    names.sort();
    names
        .pop()
        .map(|n| base.join(n))
        .ok_or_else(|| anyhow::anyhow!("no run found in {}", base.display()))
}
