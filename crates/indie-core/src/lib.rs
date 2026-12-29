//! IndieSilicon operations. Every client (CLI, desktop app, MCP server, agent) calls
//! these; none of them reimplement an operation (ADR-001).

pub mod autopilot;
pub mod chats;
pub mod community;
pub mod constraints;
pub mod diagnostics;
pub mod doctor;
pub mod equiv;
pub mod flowrun;
pub mod formal;
pub mod gls;
pub mod harness;
pub mod hierarchy;
pub mod lint;
pub mod pdk;
pub mod run;
pub mod schematic;
pub mod sim;
pub mod sta;
pub mod status;
pub mod summary;
pub mod synth;
pub mod tapeout;
pub mod test;
pub mod toolhost;
pub mod tops;

use std::path::{Path, PathBuf};

use anyhow::Result;
pub use indie_exec::{CancelToken, Toolchain};
pub use indie_project::Project;
pub use indie_tools::{Diagnostic, Severity};
pub use run::{Event, EventSink, RunRecord};

/// An open project plus the toolchain resolved for it.
#[derive(Debug)]
pub struct Workspace {
    pub project: Project,
    pub toolchain: Toolchain,
}

impl Workspace {
    /// Finds the project containing `dir` and detects backends.
    pub fn open(dir: &Path) -> Result<Self> {
        let project = Project::discover(dir)?;
        let toolchain = toolchain_for(&project);
        Ok(Self { project, toolchain })
    }

    pub fn with_toolchain(project: Project, toolchain: Toolchain) -> Self {
        Self { project, toolchain }
    }

    pub fn lint(&self, cancel: CancelToken, sink: EventSink<'_>) -> Result<RunRecord> {
        lint::run(self, cancel, sink)
    }

    pub fn sim(&self, cancel: CancelToken, sink: EventSink<'_>) -> Result<RunRecord> {
        sim::run(self, cancel, sink)
    }

    pub fn synth(&self, cancel: CancelToken, sink: EventSink<'_>) -> Result<RunRecord> {
        synth::run(self, cancel, sink)
    }

    pub fn latest_run(&self, op: &str) -> Option<serde_json::Value> {
        run::latest_run(&self.project.runs_dir(), op)
    }

    /// Design sources, failing with a clear message when none match.
    pub(crate) fn rtl_files(&self) -> Result<Vec<PathBuf>> {
        let files = self.project.rtl_files()?;
        anyhow::ensure!(
            !files.is_empty(),
            "no RTL files match [sources] rtl = {:?} in {}",
            self.project.manifest.sources.rtl,
            self.project.root().display()
        );
        Ok(files)
    }
}

/// The toolchain for a project: its `[backends]` tool preferences plus its Docker settings,
/// with the Docker `/work` mount rooted at this project (not the process's current dir), and the WSL distro
/// chosen for where the project lives (a project on a distro's disk runs its tools in that distro).
pub fn toolchain_for(project: &Project) -> Toolchain {
    let backends = &project.manifest.backends;
    let docker = indie_exec::DockerConfig::from_section(backends.docker.as_ref(), project.root());
    Toolchain::detect_in(backends.tool_prefs(), docker, Some(project.root()))
}

/// `-D` and `-I` arguments shared by Icarus and Verilator.
pub(crate) fn define_and_include_args(ws: &Workspace) -> Vec<indie_exec::Arg> {
    use indie_exec::Arg;
    let mut args = Vec::new();
    for (k, v) in &ws.project.manifest.sources.defines {
        args.push(Arg::Lit(format!("-D{k}={v}")));
    }
    for dir in ws.project.include_dirs() {
        args.push(Arg::PrefixedPath("-I".into(), dir));
    }
    args
}
