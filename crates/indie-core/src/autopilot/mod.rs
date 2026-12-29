//! Autopilot: a fixed pipeline (`lint -> sim -> formal -> synth -> flow -> signoff`) with a model
//! on a leash (ADR-018).
//!
//! The steps are deterministic code that call the existing operations. The model is consulted
//! only through [`Author`], in two places: writing the first RTL and testbench, and repairing
//! after a failing lint, sim, formal or synth step. It never picks the next step, and every file
//! it wants written reaches the disk only after an [`Approver`] says `approve` for the whole
//! batch (hard rule 4). The run ends at a signoff report (hard rule 5: a Learning PDK never meets
//! tapeout wording).
//!
//! Core has no UI code: events go out through a sink, decisions come in through the
//! [`Approver`] trait. `indie-agent` implements [`Author`] over a `Provider`; the CLI and the
//! desktop app implement [`Approver`].

mod engine;
mod events;
mod prompt;
mod steps;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::time::Duration;

use indie_project::AgentSection;
use indie_toolhost::ProposedEdit;
use indie_tools::Diagnostic;
use serde::{Deserialize, Serialize};

use crate::CancelToken;

pub use engine::{Io, Readiness, readiness, run};
pub use events::{
    ApprovalRecord, AutopilotEvent, AutopilotRecord, Decision, ModelActivity, ModelCallRecord,
    NextStep, Outcome, ProposalBatch, ProposalFile, StepRecord, StopInfo, StopReason,
};
pub use prompt::SYSTEM_PROMPT;
pub use steps::{CoreSteps, has_assertions};

/// The pipeline steps, in the order they run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Lint,
    Sim,
    Formal,
    Synth,
    Flow,
    Signoff,
}

impl Step {
    pub const ALL: [Step; 6] = [
        Step::Lint,
        Step::Sim,
        Step::Formal,
        Step::Synth,
        Step::Flow,
        Step::Signoff,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Step::Lint => "lint",
            Step::Sim => "sim",
            Step::Formal => "formal",
            Step::Synth => "synth",
            Step::Flow => "flow",
            Step::Signoff => "signoff",
        }
    }

    pub fn parse(s: &str) -> Option<Step> {
        Step::ALL.into_iter().find(|st| st.name() == s)
    }

    /// Only RTL problems are handed to the model. Flow and signoff failures need configuration
    /// choices, so the run stops and reports them.
    pub fn repairable(self) -> bool {
        matches!(self, Step::Lint | Step::Sim | Step::Formal | Step::Synth)
    }
}

/// The hard bounds of one run, from `[agent] autopilot_*` in `indie.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budget {
    /// Step runs, including repeats after a repair.
    pub max_steps: u32,
    /// Repair rounds per failing step.
    pub max_repairs: u32,
    /// Seconds the model calls may take in total. Flow time is not counted.
    pub max_model_secs: u64,
    /// Input plus output tokens over all model calls.
    pub max_tokens: u64,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            max_steps: 30,
            max_repairs: 3,
            max_model_secs: 20 * 60,
            max_tokens: 400_000,
        }
    }
}

impl Budget {
    pub fn from_section(section: Option<&AgentSection>) -> Self {
        let d = Self::default();
        let Some(s) = section else { return d };
        Self {
            max_steps: s.autopilot_max_steps.unwrap_or(d.max_steps).max(1),
            max_repairs: s.autopilot_max_repairs.unwrap_or(d.max_repairs),
            max_model_secs: s
                .autopilot_max_minutes
                .map_or(d.max_model_secs, |m| u64::from(m.max(1)) * 60),
            max_tokens: s.autopilot_max_tokens.unwrap_or(d.max_tokens).max(1),
        }
    }
}

/// What to build.
#[derive(Debug, Clone)]
pub struct Request {
    /// `Some`: the model writes the RTL and a testbench from this prompt. `None`: the project's
    /// own files are used and only the mechanical steps run.
    pub prompt: Option<String>,
    /// With no prompt: let the model repair failing steps (proposals still need approval).
    pub repair: bool,
    /// The last step to run (default: signoff).
    pub until: Step,
    /// `Some(true)` always runs formal, `Some(false)` never; `None` runs it only when the RTL
    /// has assertions (or `[agent] autopilot_formal` says so).
    pub formal: Option<bool>,
    /// Recorded in the run record; the unattended [`Approver`] is the caller's choice.
    pub approve_all: bool,
    /// Names for the record and the `started` event.
    pub provider: String,
    pub model: String,
}

impl Request {
    pub fn new(prompt: Option<String>) -> Self {
        Self {
            prompt,
            repair: false,
            until: Step::Signoff,
            formal: None,
            approve_all: false,
            provider: String::new(),
            model: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    /// The first RTL and testbench from the prompt.
    Write,
    /// A fix for a failing step.
    Repair,
}

/// One request to the model.
#[derive(Debug, Clone)]
pub struct ModelTask {
    /// The project root. The author may read project files through it, never write.
    pub root: PathBuf,
    pub purpose: Purpose,
    pub step: Option<Step>,
    pub system: String,
    pub prompt: String,
    /// What is left of the model-time budget; the call must give up after this.
    pub deadline: Duration,
}

/// What the model proposed. `edits` are proposals only; nothing has been written.
#[derive(Debug, Clone, Default)]
pub struct ModelReply {
    pub edits: Vec<ProposedEdit>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// What the model did, in a few words ("called propose_edit x2", "answered in text only"),
    /// for the record and for the report when it proposed nothing usable.
    pub note: String,
}

#[derive(Debug)]
pub enum AuthorError {
    Cancelled,
    TimedOut,
    Failed(String),
}

impl std::fmt::Display for AuthorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AuthorError::Cancelled => f.write_str("cancelled"),
            AuthorError::TimedOut => f.write_str("the model did not answer in time"),
            AuthorError::Failed(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for AuthorError {}

/// The model, as the engine sees it (one blocking call, cancellable). `live` gets what the model
/// writes and calls while it works, for watching; the reply is what counts.
pub trait Author {
    fn author(
        &mut self,
        task: &ModelTask,
        cancel: &CancelToken,
        live: &mut dyn FnMut(ModelActivity),
    ) -> Result<ModelReply, AuthorError>;
}

/// Decides about one batch of proposals. `automatic` approvers (`--approve-all`) say so, and the
/// record keeps that.
pub trait Approver {
    fn decide(&mut self, batch: &ProposalBatch, cancel: &CancelToken) -> Decision;
    fn automatic(&self) -> bool {
        false
    }
}

/// Approves everything (`indie build --approve-all`).
pub struct ApproveAll;

impl Approver for ApproveAll {
    fn decide(&mut self, _: &ProposalBatch, _: &CancelToken) -> Decision {
        Decision::Approve
    }
    fn automatic(&self) -> bool {
        true
    }
}

/// Never decides: the run stops as `waiting_for_approval` with the batch in the event stream.
pub struct NoApprover;

impl Approver for NoApprover {
    fn decide(&mut self, _: &ProposalBatch, _: &CancelToken) -> Decision {
        Decision::Pending
    }
}

/// `--rtl` / `--tb`: replace the source globs for this run (in memory). Paths stay inside the
/// project: no absolute path, no `..`.
pub fn override_sources(
    ws: &mut crate::Workspace,
    rtl: &[String],
    tb: &[String],
) -> anyhow::Result<()> {
    for f in rtl.iter().chain(tb) {
        let p = std::path::Path::new(f);
        // Only plain names: no root, no drive prefix (`C:x.v` is neither absolute nor rooted), no `..`.
        let bad = p.components().any(|c| {
            !matches!(
                c,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        });
        if bad || f.is_empty() {
            anyhow::bail!("'{f}' must be a path inside the project (no absolute path, no '..')");
        }
    }
    ws.project.manifest.sources.rtl = rtl.iter().map(|f| f.replace('\\', "/")).collect();
    if !tb.is_empty() {
        let Some(sim) = ws.project.manifest.sim.as_mut() else {
            anyhow::bail!(
                "--tb needs a [sim] section in indie.toml (it names the testbench top module)"
            );
        };
        sim.testbench = tb.iter().map(|f| f.replace('\\', "/")).collect();
    }
    if ws.project.rtl_files()?.is_empty() {
        anyhow::bail!("--rtl {rtl:?} matches no file in the project");
    }
    Ok(())
}

/// Where a step runner may put reports, and what it may skip.
pub struct StepContext<'a> {
    pub cancel: &'a CancelToken,
    /// The autopilot run folder, for reports a step produces.
    pub report_dir: &'a std::path::Path,
    /// The successful physical run produced by this Autopilot invocation.
    pub flow_run: Option<&'a std::path::Path>,
    /// The step is optional (formal that was not asked for): a missing tool means skip.
    pub optional: bool,
}

/// What one step reported.
#[derive(Debug, Clone, Default)]
pub struct StepOutcome {
    pub ok: bool,
    pub skipped: bool,
    pub summary: String,
    pub diagnostics: Vec<Diagnostic>,
    pub log_tail: String,
    pub run_dir: Option<PathBuf>,
    pub reports: Vec<PathBuf>,
    pub signoff: Option<SignoffInfo>,
}

/// The signoff verdict the engine needs for the final report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignoffInfo {
    /// Signoff-clean on a PDK that can be manufactured (from `manufacturing_ready`).
    pub ready: bool,
}

/// Runs one step. `Err` means the step could not run at all (missing tool, bad config): the run
/// stops, the model is not asked. `Ok` with `ok == false` is a design problem.
pub trait StepRunner {
    fn run(
        &self,
        step: Step,
        ws: &crate::Workspace,
        cx: &StepContext<'_>,
    ) -> anyhow::Result<StepOutcome>;
}
