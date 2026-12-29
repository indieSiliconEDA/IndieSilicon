//! Tauri bridge for the same project-local optimizer used by the CLI.

use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use indie_core::{Project, harness};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    List,
    Plan,
    Start { id: String, digest: String },
    Pause { id: String },
    Resume { id: String },
    Recover { id: String, tools_stopped: bool },
    Cancel { id: String },
    Confirm { id: String, candidate: u8 },
    Propose { id: String },
    Apply { id: String, reviewed_diff: String },
}

fn worker() -> Result<PathBuf> {
    let app = std::env::current_exe()?;
    let exe = app.with_file_name(format!("indie{}", std::env::consts::EXE_SUFFIX));
    ensure!(
        exe.is_file(),
        "this build has no IndieSilicon CLI beside the app; build the indie-cli package"
    );
    Ok(exe)
}

fn dispatch(root: String, action: Action) -> Result<Value> {
    let project = Project::discover(&PathBuf::from(root))?;
    match action {
        Action::List => Ok(json!(harness::list(&project)?)),
        Action::Plan => {
            let plan = harness::plan(&project, 6, 43200)?;
            Ok(json!({"plan":plan,"digest":plan.approval_digest()?}))
        }
        Action::Start { id, digest } => {
            let plan = harness::plan(&project, 6, 43200)?;
            ensure!(
                digest == plan.approval_digest()?,
                "plan changed; preview it again"
            );
            let exe = worker()?;
            harness::create(&project, &id, &plan)?;
            Ok(json!({"pid":harness::launch_worker(&exe, &project, &id, None)?}))
        }
        Action::Pause { id } => {
            harness::pause(&project, &id)?;
            Ok(Value::Null)
        }
        Action::Cancel { id } => {
            harness::cancel(&project, &id)?;
            Ok(Value::Null)
        }
        Action::Resume { id } => {
            ensure!(
                harness::status(&project, &id)?.state == "paused",
                "campaign is not paused"
            );
            Ok(json!({"pid":harness::launch_worker(&worker()?, &project, &id, None)?}))
        }
        Action::Recover { id, tools_stopped } => {
            ensure!(tools_stopped, "verify the EDA children are stopped");
            harness::recover(&project, &id)?;
            Ok(Value::Null)
        }
        Action::Confirm { id, candidate } => {
            let status = harness::status(&project, &id)?;
            ensure!(
                status.state == "waiting_for_selection",
                "campaign is not waiting for a selection"
            );
            let trial = status
                .attempts
                .iter()
                .find(|trial| trial.number == candidate)
                .context("unknown trial")?;
            ensure!(
                !trial.settings.is_empty()
                    && trial
                        .evidence
                        .as_ref()
                        .is_some_and(|result| result.blockers.is_empty()),
                "trial does not qualify"
            );
            Ok(json!({"pid":harness::launch_worker(&worker()?, &project, &id, Some(candidate))?}))
        }
        Action::Propose { id } => Ok(json!(harness::propose(&project, &id)?.unified_diff)),
        Action::Apply { id, reviewed_diff } => {
            harness::apply_confirmation(&project, &id, &reviewed_diff)?;
            Ok(Value::Null)
        }
    }
}

#[tauri::command]
pub async fn optimization(root: String, action: Action) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || dispatch(root, action))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("{error:#}"))
}
