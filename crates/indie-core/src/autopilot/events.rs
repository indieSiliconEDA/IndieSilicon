//! The stable event stream and the run record of an autopilot run. The desktop app renders
//! these in the Design stage; the CLI prints them or emits them as JSON lines.

use serde::{Deserialize, Serialize};

use super::{Budget, Purpose, Step};
use crate::status::PdkKind;

/// A person's (or an unattended policy's) answer to one batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Approve,
    Reject,
    /// No answer available (no terminal, closed input): the run stops as `waiting_for_approval`.
    Pending,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalFile {
    pub path: String,
    pub new_file: bool,
    pub rationale: String,
    pub diff: String,
}

/// All file proposals of one model round, shown and approved together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalBatch {
    /// 1-based, per run.
    pub batch: u32,
    pub purpose: Purpose,
    pub step: Option<Step>,
    pub files: Vec<ProposalFile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    StepFailed,
    RepairLimit,
    NoProposal,
    MaxSteps,
    MaxModelTime,
    MaxTokens,
    WaitingForApproval,
    Rejected,
    Cancelled,
    ModelError,
    /// A step could not run at all (missing tool, bad settings).
    StepError,
    ApplyFailed,
    Setup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Succeeded,
    Failed,
    BudgetExhausted,
    WaitingForApproval,
    Rejected,
    Cancelled,
}

impl StopReason {
    pub fn outcome(self) -> Outcome {
        match self {
            StopReason::MaxSteps | StopReason::MaxModelTime | StopReason::MaxTokens => {
                Outcome::BudgetExhausted
            }
            StopReason::WaitingForApproval => Outcome::WaitingForApproval,
            StopReason::Rejected => Outcome::Rejected,
            StopReason::Cancelled => Outcome::Cancelled,
            _ => Outcome::Failed,
        }
    }
}

/// What a person may do next. Only ever set for a manufacturable PDK whose signoff is ready, and
/// it names a command that has its own gate: core never runs it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NextStep {
    pub command: String,
    pub note: String,
}

/// What the model does during one call, as it happens. Only in the event stream (the Monitor),
/// never in `autopilot.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ModelActivity {
    /// Answer text as it streams, a few deltas merged.
    Text { text: String },
    ToolCall {
        id: String,
        name: String,
        input: serde_json::Value,
    },
    /// `output` is clipped (a whole file read back is not worth sending twice).
    ToolResult {
        id: String,
        name: String,
        output: String,
        is_error: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AutopilotEvent {
    Started {
        run_id: String,
        prompt: Option<String>,
        provider: String,
        model: String,
        approve_all: bool,
        pdk: Option<String>,
        pdk_kind: Option<PdkKind>,
        steps: Vec<Step>,
        budget: Budget,
    },
    StepStarted {
        step: Step,
        attempt: u32,
    },
    StepFinished {
        step: Step,
        ok: bool,
        skipped: bool,
        summary: String,
        run_dir: Option<String>,
        duration_ms: u64,
    },
    /// Sent before each model call. The request text is not in the stream.
    ModelRequest {
        purpose: Purpose,
        step: Option<Step>,
        attempt: u32,
    },
    /// Token counts are 0 when the provider did not report them. `rejected` lists proposals the
    /// engine refused (path outside the project, not a Verilog file, ...).
    /// Live, between `ModelRequest` and `ModelResponse`.
    ModelActivity {
        activity: ModelActivity,
    },
    ModelResponse {
        input_tokens: u64,
        output_tokens: u64,
        files: usize,
        rejected: Vec<String>,
        note: String,
        duration_ms: u64,
    },
    ProposalBatch(ProposalBatch),
    Approval {
        batch: u32,
        decision: Decision,
        automatic: bool,
    },
    RepairAttempt {
        step: Step,
        n: u32,
        of: u32,
    },
    Stopped {
        reason: StopReason,
        step: Option<Step>,
        message: String,
    },
    Finished {
        outcome: Outcome,
        /// The final report as plain text.
        report: String,
        report_paths: Vec<String>,
        next_step: Option<NextStep>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepRecord {
    pub step: Step,
    pub attempt: u32,
    pub ok: bool,
    pub skipped: bool,
    pub summary: String,
    pub run_dir: Option<String>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCallRecord {
    pub purpose: Purpose,
    pub step: Option<Step>,
    pub attempt: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub files: usize,
    pub rejected: Vec<String>,
    pub note: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRecord {
    pub batch: u32,
    pub files: Vec<String>,
    pub decision: Decision,
    pub automatic: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopInfo {
    pub reason: StopReason,
    pub step: Option<Step>,
    pub message: String,
}

/// `autopilot.json` in the run folder. No API keys and no model response text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutopilotRecord {
    pub run_id: String,
    pub prompt: Option<String>,
    pub provider: String,
    pub model: String,
    pub approve_all: bool,
    pub pdk: Option<String>,
    pub pdk_kind: Option<PdkKind>,
    pub budget: Budget,
    pub steps: Vec<StepRecord>,
    pub model_calls: Vec<ModelCallRecord>,
    pub approvals: Vec<ApprovalRecord>,
    pub outcome: Outcome,
    pub stop: Option<StopInfo>,
    pub tokens: u64,
    pub model_ms: u64,
    pub duration_ms: u64,
    pub report: String,
    pub report_paths: Vec<String>,
    pub next_step: Option<NextStep>,
}
