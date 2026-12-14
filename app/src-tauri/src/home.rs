//! Backend of the Home page: the recent-projects list (an app preference, kept in
//! `recent.json` next to `settings.json`) and `project_summary` (the same data as
//! `indie info --json`). Reads files only; nothing runs, so nothing to cancel.

use std::path::{Path, PathBuf};

use indie_core::summary::{ProjectSummary, project_summary as core_summary};
use indie_project::Project;
use serde::{Deserialize, Serialize};
use tauri::AppHandle;

pub const RECENT_FILE: &str = "recent.json";
pub const MAX_RECENT: usize = 10;

/// What is stored: the folder and when it was last opened. Nothing else.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentEntry {
    pub path: String,
    /// RFC 3339.
    pub opened_at: String,
}

#[derive(Serialize, Deserialize, Default)]
struct RecentFile {
    projects: Vec<RecentEntry>,
}

/// One row of the Recent Designs table. `summary` is null when the folder no longer holds a
/// readable `indie.toml`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecentProject {
    pub path: String,
    pub name: String,
    pub opened_at: String,
    pub summary: Option<ProjectSummary>,
    /// The distro and Linux path when the project is stored inside a WSL distro (the engine).
    pub engine: Option<crate::commands::EngineLocation>,
}

fn file(dir: &Path) -> PathBuf {
    dir.join(RECENT_FILE)
}

/// The stored entries, newest first. A missing or unreadable file is an empty list, and
/// entries whose folder is gone are dropped.
fn read_entries(dir: &Path) -> Vec<RecentEntry> {
    let text = std::fs::read_to_string(file(dir)).unwrap_or_default();
    let parsed: RecentFile = serde_json::from_str(&text).unwrap_or_default();
    parsed
        .projects
        .into_iter()
        .filter(|e| Path::new(&e.path).is_dir())
        .take(MAX_RECENT)
        .collect()
}

/// Atomic: temp file in the same directory, then rename.
fn write_entries(dir: &Path, projects: Vec<RecentEntry>) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let tmp = dir.join(format!("{RECENT_FILE}.tmp"));
    let json = serde_json::to_string_pretty(&RecentFile { projects }).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, json + "\n")
        .map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, file(dir)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot replace {}: {e}", file(dir).display())
    })
}

/// The key two spellings of one folder share.
fn canonical(path: &str) -> String {
    dunce::canonicalize(path)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string())
}

/// Puts `path` first (dedupe by canonical path), keeps at most [`MAX_RECENT`].
pub fn add_to(dir: &Path, path: &str, now: &str) -> Result<(), String> {
    let path = dunce::canonicalize(path)
        .map_err(|e| format!("cannot open {path}: {e}"))?
        .to_string_lossy()
        .into_owned();
    let mut list = read_entries(dir);
    list.retain(|e| canonical(&e.path) != path);
    list.insert(
        0,
        RecentEntry {
            path,
            opened_at: now.into(),
        },
    );
    list.truncate(MAX_RECENT);
    write_entries(dir, list)
}

/// Removes `path` from the list (a no-op when it is not there).
pub fn remove_from(dir: &Path, path: &str) -> Result<(), String> {
    let key = canonical(path);
    let mut list = read_entries(dir);
    let before = list.len();
    list.retain(|e| canonical(&e.path) != key);
    if list.len() == before {
        return Ok(());
    }
    write_entries(dir, list)
}

fn rows(dir: &Path) -> Vec<RecentProject> {
    read_entries(dir)
        .into_iter()
        .map(|e| {
            let summary = Project::load(Path::new(&e.path))
                .ok()
                .map(|p| core_summary(&p));
            let name = summary.as_ref().map_or_else(
                || {
                    Path::new(&e.path)
                        .file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
                },
                |s| s.name.clone(),
            );
            RecentProject {
                engine: crate::commands::engine_location(&e.path),
                path: e.path,
                name,
                opened_at: e.opened_at,
                summary,
            }
        })
        .collect()
}

fn summary_of(root: &Path) -> Result<ProjectSummary, String> {
    let project = Project::discover(root).map_err(|e| e.to_string())?;
    Ok(core_summary(&project))
}

async fn blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("background task failed: {e}"))?
}

/// The recent projects, newest first, with a summary of each.
#[tauri::command]
pub async fn recent_projects(app: AppHandle) -> Result<Vec<RecentProject>, String> {
    let dir = crate::settings::config_dir(&app)?;
    blocking(move || Ok(rows(&dir))).await
}

/// Records that `path` was just opened.
#[tauri::command]
pub async fn recent_add(app: AppHandle, path: String) -> Result<(), String> {
    let dir = crate::settings::config_dir(&app)?;
    blocking(move || add_to(&dir, &path, &chrono::Local::now().to_rfc3339())).await
}

#[tauri::command]
pub async fn recent_remove(app: AppHandle, path: String) -> Result<(), String> {
    let dir = crate::settings::config_dir(&app)?;
    blocking(move || remove_from(&dir, &path)).await
}

/// The summary of the project at `root` (the same data as `indie info --json`).
#[tauri::command]
pub async fn project_summary(root: String) -> Result<ProjectSummary, String> {
    blocking(move || summary_of(Path::new(&root))).await
}

/// Share to community (ADR-022): opens a prefilled GitHub Discussions post about the project.
/// The address is built here from the summary, so the webview cannot open another page.
#[tauri::command]
pub async fn community_share(root: String) -> Result<(), String> {
    blocking(move || {
        let url = indie_core::community::share_url(&summary_of(Path::new(&root))?);
        crate::assistant::open_in_browser(&url)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(parent: &Path, name: &str) -> String {
        let root = parent.join(name);
        indie_project::templates::create(&root, name, "counter").unwrap();
        root.to_string_lossy().into_owned()
    }

    fn paths(dir: &Path) -> Vec<String> {
        read_entries(dir).into_iter().map(|e| e.path).collect()
    }

    #[test]
    fn home_add_puts_newest_first_and_dedupes_by_canonical_path() {
        let t = tempfile::tempdir().unwrap();
        let cfg = t.path().join("cfg");
        let (a, b) = (project(t.path(), "a"), project(t.path(), "b"));
        add_to(&cfg, &a, "2026-11-30T10:00:00+00:00").unwrap();
        add_to(&cfg, &b, "2026-11-30T11:00:00+00:00").unwrap();
        // The same folder through a `..` detour is not a second entry.
        let detour = format!("{b}/../a");
        add_to(&cfg, &detour, "2026-11-30T12:00:00+00:00").unwrap();
        let list = read_entries(&cfg);
        assert_eq!(list.len(), 2);
        assert_eq!(canonical(&list[0].path), canonical(&a));
        assert_eq!(list[0].opened_at, "2026-11-30T12:00:00+00:00");
        assert_eq!(canonical(&list[1].path), canonical(&b));
    }

    #[test]
    fn home_list_keeps_at_most_ten() {
        let t = tempfile::tempdir().unwrap();
        let cfg = t.path().join("cfg");
        for i in 0..12 {
            add_to(&cfg, &project(t.path(), &format!("p{i}")), "t").unwrap();
        }
        let list = paths(&cfg);
        assert_eq!(list.len(), MAX_RECENT);
        assert!(list[0].ends_with("p11"));
    }

    #[test]
    fn home_remove_drops_one_and_ignores_unknown() {
        let t = tempfile::tempdir().unwrap();
        let cfg = t.path().join("cfg");
        let (a, b) = (project(t.path(), "a"), project(t.path(), "b"));
        add_to(&cfg, &a, "t").unwrap();
        add_to(&cfg, &b, "t").unwrap();
        remove_from(&cfg, &a).unwrap();
        remove_from(&cfg, "no/such/folder").unwrap();
        let list = paths(&cfg);
        assert_eq!(list.len(), 1);
        assert_eq!(canonical(&list[0]), canonical(&b));
    }

    #[test]
    fn home_missing_folders_are_dropped_when_read() {
        let t = tempfile::tempdir().unwrap();
        let cfg = t.path().join("cfg");
        let (a, b) = (project(t.path(), "a"), project(t.path(), "b"));
        add_to(&cfg, &a, "t").unwrap();
        add_to(&cfg, &b, "t").unwrap();
        std::fs::remove_dir_all(&a).unwrap();
        let rows = rows(&cfg);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "b");
        assert!(rows[0].summary.is_some());
    }

    #[test]
    fn home_add_of_a_missing_folder_fails_and_a_corrupt_file_reads_empty() {
        let t = tempfile::tempdir().unwrap();
        let cfg = t.path().join("cfg");
        assert!(add_to(&cfg, &t.path().join("nope").to_string_lossy(), "t").is_err());
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(file(&cfg), "{ not json").unwrap();
        assert!(read_entries(&cfg).is_empty());
        // No temp file is left behind by a write.
        add_to(&cfg, &project(t.path(), "a"), "t").unwrap();
        assert!(!cfg.join("recent.json.tmp").exists());
    }

    #[test]
    fn home_summary_of_a_fresh_project_and_of_a_plain_folder() {
        let t = tempfile::tempdir().unwrap();
        let root = project(t.path(), "demo");
        assert_eq!(summary_of(Path::new(&root)).unwrap().name, "demo");
        assert!(summary_of(t.path()).is_err());
    }
}
