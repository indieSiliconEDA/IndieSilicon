//! The input of one flow run.

use std::path::PathBuf;

use serde::Serialize;

use crate::config::FlowConfig;
use crate::workdir::WorkdirHandle;

#[derive(Debug, Clone, Serialize)]
pub struct RecipePlugin {
    /// Absolute host path resolved inside the project by the recipe loader.
    pub path: PathBuf,
    pub sha256: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct RecipeOptions {
    pub substitutions: serde_json::Map<String, serde_json::Value>,
    pub plugin: Option<RecipePlugin>,
}

/// One run of a flow. The caller (the `indie flow` command, the app or the agent tool) creates
/// the run directory with [`crate::rundir::create`], prepares the workdir with a
/// [`crate::LinuxWorkdir`] and builds the config with [`FlowConfig::from_project`].
#[derive(Debug, Clone, Serialize)]
pub struct FlowRequest {
    /// Start here and reuse the results of earlier steps from `resume_from`. `None` = the first
    /// step.
    pub from_step: Option<String>,
    /// Stop after this step. `None` = the last step.
    pub to_step: Option<String>,
    /// Optional steps to leave out.
    pub skip: Vec<String>,
    /// A previous run directory (host path) whose final state the steps before `from_step`
    /// are taken from. Required when `from_step` is not the first step. It must be inside the
    /// project, so it is inside the workdir too.
    pub resume_from: Option<PathBuf>,
    /// Record or validate a checkpoint for an isolated optimizer run.
    pub audit_checkpoint: bool,
    pub recipe: Option<RecipeOptions>,
    /// The new run directory on the host, `<project>/runs/flow/<timestamp>` (created by
    /// [`crate::rundir::create`]). Must be inside `workdir.host_root`.
    pub run_dir: PathBuf,
    pub workdir: WorkdirHandle,
    pub config: FlowConfig,
}
