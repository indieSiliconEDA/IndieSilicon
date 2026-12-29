//! The RTL-to-GDS flow contract (ADR-013). Interfaces, a scripted fake and a few small shared
//! helpers; no flow logic. The real flows are filled in by later tasks:
//!
//! | Module | Owner | What |
//! |---|---|---|
//! | [`librelane`] | 6A-librelane | LibreLane through the `shim/` Python process |
//! | [`orfs`] | 6B-orfs | OpenROAD-flow-scripts through `make` |
//! | [`history`] | 6E-run-history | listing and diffing flow runs |
//! | [`wsl_mirror`] | 6G-wsl-mirror | the `LinuxWorkdir` that mirrors a project into WSL ext4 |
//!
//! This crate deliberately does not depend on `indie-core`: `indie-core` will depend on it to
//! expose flow operations to the agent and MCP tool layer without a cycle. Run directories and
//! `run.json` follow the `indie-core` conventions (ADR-004, ADR-007) through [`rundir`].

pub mod config;
pub mod event;
pub mod explain;
pub mod flow;
pub mod history;
pub mod librelane;
pub mod metrics;
pub mod orfs;
pub mod plan;
pub mod request;
pub mod result;
pub mod rundir;
pub mod step;
pub mod variables;
pub mod workdir;
pub mod wsl_mirror;

#[cfg(any(test, feature = "test-util"))]
pub mod fake;

pub use config::{DesignInputs, EngineKind, FlowConfig, select_engine};
pub use event::{FlowEvent, FlowSink};
pub use flow::Flow;
pub use indie_exec::CancelToken;
pub use indie_tools::{Diagnostic, Severity};
pub use metrics::{FlowMetrics, LIBRELANE_METRICS, MetricMap, ORFS_METRICS};
pub use plan::{PlanError, PlannedStep, StepAction, plan_steps};
pub use request::{FlowRequest, RecipeOptions, RecipePlugin};
pub use result::{FlowArtifact, FlowResult, ResultBuilder, StepResult, artifact_kind};
pub use step::{StepInfo, StepState};
pub use variables::{
    Invalidation, Issue, VarSpec, VarType, VariableSet, edit_config, read_config, variables,
};
pub use workdir::{LinuxWorkdir, PassThrough, WorkdirHandle};
