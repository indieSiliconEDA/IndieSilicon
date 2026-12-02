//! Backend of the stage dots: `indie_core::status::project_status` (the same data as
//! `indie status --json`). Reads the manifest and `runs/` only; nothing runs, so nothing
//! to cancel.

use std::path::Path;

use indie_core::status::{self as core, ProjectStatus};
use indie_project::Project;

fn status_of(root: &Path) -> Result<ProjectStatus, String> {
    let project = Project::discover(root).map_err(|e| e.to_string())?;
    Ok(core::project_status(&project))
}

/// The state of the five stages of the project at `root`.
#[tauri::command]
pub async fn project_status(root: String) -> Result<ProjectStatus, String> {
    tauri::async_runtime::spawn_blocking(move || status_of(Path::new(&root)))
        .await
        .map_err(|e| format!("background task failed: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_template_project_has_five_stages() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("demo");
        indie_project::templates::create(&root, "demo", "counter").unwrap();
        let s = status_of(&root).unwrap();
        assert_eq!(s.stages.len(), 5);
        assert!(status_of(t.path()).is_err());
    }
}
