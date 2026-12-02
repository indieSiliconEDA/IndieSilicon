//! The `Flow` trait.

use anyhow::Result;
use indie_exec::CancelToken;

use crate::config::FlowConfig;
use crate::event::FlowSink;
use crate::request::FlowRequest;
use crate::result::FlowResult;
use crate::step::StepInfo;

/// A physical-design flow: LibreLane (6A), ORFS (6B) or the scripted [`crate::fake::FakeFlow`].
///
/// Contract for `run`:
/// - Validate the request with [`crate::plan_steps`] before starting anything. A bad request is
///   an `Err`, and no event is sent.
/// - Send `FlowStarted`, then the events of each step in order (see [`crate::FlowEvent`]) and
///   `FlowFinished` last. Hand every event to a [`crate::result::ResultBuilder`] too, and
///   return its result, so the stream and the result agree.
/// - A failed step does not have to end the run: LibreLane defers checker failures and runs
///   on (ADR-015). When a flow does stop early, later steps get
///   `StepFinished { state: skipped }`. Either way the run returns
///   `Ok(FlowResult { ok: false, .. })`: a failing design is a result, not an error. `Err` is
///   for "could not run" (no backend, missing PDK, bad config).
/// - Check `cancel` between steps and pass it to every process (CLAUDE.md rule 6). A cancelled
///   run ends with `FlowFinished { cancelled: true }` and the process tree is dead before
///   `run` returns.
/// - Write step logs under `req.run_dir` (host path) and sync them back through the flow's
///   `LinuxWorkdir` (passed to the flow's constructor, e.g. `LibreLaneFlow::new`) before
///   returning, also after a failure or a cancel.
pub trait Flow: Send + Sync {
    /// Stable id: `librelane`, `orfs`.
    fn id(&self) -> &str;

    /// The steps in order. Needs no tools and no PDK installation, so the UI can draw the flow
    /// graph for a project that was never run.
    fn steps(&self, cfg: &FlowConfig) -> Vec<StepInfo>;

    fn run(
        &self,
        req: FlowRequest,
        events: FlowSink<'_>,
        cancel: &CancelToken,
    ) -> Result<FlowResult>;
}
