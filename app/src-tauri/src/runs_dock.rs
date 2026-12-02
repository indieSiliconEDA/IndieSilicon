//! Backend of the bottom dock: the Runs table (`runs_list`, every operation, newest first) and
//! the Logs tab for a past run (`run_log`). Reads `runs/` only; nothing runs, so nothing to
//! cancel. Same data as `indie runs --json`.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::{Context, Result, bail};
use indie_flow::history::{RunEntry, RunIndex, RunQuery, RunStatus};
use indie_project::Project;
use serde::Serialize;

use crate::files::resolve_user_path;

/// Most rows one call returns, whatever the UI asks for.
pub const MAX_LIST: usize = 1000;
/// Most log bytes one call returns, whatever the UI asks for.
pub const MAX_LOG_BYTES: u64 = 8 * 1024 * 1024;

/// One row of the Runs table.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DockRun {
    /// Position in the project's history, 1 = oldest (`indie runs --json` calls it `number` too).
    pub number: usize,
    /// `op/name`, the id `run_log` takes apart again and `indie runs diff` accepts.
    pub id: String,
    pub op: String,
    pub name: String,
    pub status: RunStatus,
    pub duration_ms: Option<u64>,
    /// RFC 3339.
    pub started: Option<String>,
    pub summary: String,
    /// The design the run belongs to: the project's top module.
    pub design: String,
    pub errors: usize,
    pub warnings: usize,
}

fn row(index: &RunIndex, e: &RunEntry, design: &str) -> DockRun {
    DockRun {
        number: index.number_of(e),
        id: e.id(),
        op: e.op.clone(),
        name: e.name.clone(),
        status: e.status,
        duration_ms: e.duration_ms,
        started: e.started.map(|s| s.to_rfc3339()),
        summary: e.summary.clone(),
        design: design.to_string(),
        errors: e.errors,
        warnings: e.warnings,
    }
}

/// The newest `limit` runs of every operation, newest first.
pub fn list(project: &Project, limit: usize) -> Vec<DockRun> {
    let index = RunIndex::scan(&project.runs_dir());
    let design = &project.manifest.project.top;
    index
        .list(&RunQuery {
            limit: Some(limit.clamp(1, MAX_LIST)),
            ..Default::default()
        })
        .into_iter()
        .map(|e| row(&index, e, design))
        .collect()
}

/// What the Logs tab shows for a past run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunLog {
    pub text: String,
    /// True when the log is longer than the cap: `text` is its end, starting at a line boundary.
    pub truncated: bool,
    /// Size of the whole `log.txt`.
    pub total_bytes: u64,
}

/// A run directory component: ASCII letters, digits, `-` and `_` only, so `..`, separators,
/// drive letters and absolute paths never get as far as the file system.
fn component(what: &str, s: &str) -> Result<()> {
    if s.is_empty()
        || s.len() > 64
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        bail!("invalid run {what} '{s}'");
    }
    Ok(())
}

/// The last `max_bytes` of `runs/<op>/<id>/log.txt`.
pub fn read_log(root: &Path, op: &str, id: &str, max_bytes: u64) -> Result<RunLog> {
    component("operation", op)?;
    component("id", id)?;
    let path = resolve_user_path(root, &format!("runs/{op}/{id}/log.txt"))?;
    let mut file =
        std::fs::File::open(&path).with_context(|| format!("no log for run {op}/{id}"))?;
    let total = file.metadata()?.len();
    let cap = max_bytes.clamp(1, MAX_LOG_BYTES);
    let start = total.saturating_sub(cap);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::with_capacity((total - start) as usize);
    file.take(cap).read_to_end(&mut bytes)?;
    if start > 0 {
        // Begin on a whole line, not in the middle of one.
        let cut = bytes
            .iter()
            .position(|b| *b == b'\n')
            .map_or(bytes.len(), |i| i + 1);
        bytes.drain(..cut);
    }
    Ok(RunLog {
        text: String::from_utf8_lossy(&bytes).into_owned(),
        truncated: start > 0,
        total_bytes: total,
    })
}

fn open(root: &str) -> Result<Project, String> {
    Project::discover(Path::new(root)).map_err(|e| e.to_string())
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("background task failed: {e}"))?
}

/// The newest `limit` runs of every operation of the project at `root`.
#[tauri::command]
pub async fn runs_list(root: String, limit: usize) -> Result<Vec<DockRun>, String> {
    blocking(move || Ok(list(&open(&root)?, limit))).await
}

/// The end of the log of one past run (`op` and `id` are the two halves of `DockRun::id`).
#[tauri::command]
pub async fn run_log(
    root: String,
    op: String,
    id: String,
    max_bytes: u64,
) -> Result<RunLog, String> {
    blocking(move || {
        read_log(open(&root)?.root(), &op, &id, max_bytes).map_err(|e| format!("{e:#}"))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> (tempfile::TempDir, Project) {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("demo");
        indie_project::templates::create(&root, "demo", "counter").unwrap();
        let p = Project::discover(&root).unwrap();
        (t, p)
    }

    fn put(p: &Project, op: &str, name: &str, ok: bool, log: &str) {
        let d = p.runs_dir().join(op).join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("log.txt"), log).unwrap();
        let rec = serde_json::json!({"op": op, "ok": ok, "summary": "s", "started": "2026-11-01T09:00:00+00:00",
            "duration_ms": 1500, "commands": [], "diagnostics": [{"severity": "error"}], "artifacts": [], "metrics": {}});
        std::fs::write(d.join("run.json"), rec.to_string()).unwrap();
    }

    #[test]
    fn lists_every_operation_newest_first_with_numbers_and_the_design() {
        let (_t, p) = project();
        put(&p, "sim", "20261101-090000", true, "a\n");
        put(&p, "lint", "20261102-090000", false, "b\n");
        put(&p, "sim", "20261103-090000", true, "c\n");
        let rows = list(&p, 50);
        assert_eq!(
            rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            [
                "sim/20261103-090000",
                "lint/20261102-090000",
                "sim/20261101-090000"
            ]
        );
        assert_eq!(rows.iter().map(|r| r.number).collect::<Vec<_>>(), [3, 2, 1]);
        assert_eq!(rows[1].status, RunStatus::Failed);
        assert_eq!((rows[1].duration_ms, rows[1].errors), (Some(1500), 1));
        assert_eq!(rows[0].design, p.manifest.project.top);
        // A limit keeps the newest and the numbers of the survivors.
        let two = list(&p, 2);
        assert_eq!(two.iter().map(|r| r.number).collect::<Vec<_>>(), [3, 2]);
        assert!(list(&project().1, 10).is_empty());
    }

    #[test]
    fn reads_a_log_and_caps_it_at_a_line_boundary() {
        let (_t, p) = project();
        put(&p, "sim", "20261101-090000", true, "one\ntwo\nthree\n");
        let all = read_log(p.root(), "sim", "20261101-090000", 1000).unwrap();
        assert_eq!(
            (all.text.as_str(), all.truncated, all.total_bytes),
            ("one\ntwo\nthree\n", false, 14)
        );
        // 8 bytes would start inside "two": the partial line is dropped.
        let tail = read_log(p.root(), "sim", "20261101-090000", 8).unwrap();
        assert_eq!((tail.text.as_str(), tail.truncated), ("three\n", true));
        // The hard cap applies whatever the caller asks for.
        let big = "x".repeat(100) + "\n";
        put(
            &p,
            "sim",
            "20261102-090000",
            true,
            &big.repeat((MAX_LOG_BYTES as usize / 101) + 50),
        );
        let capped = read_log(p.root(), "sim", "20261102-090000", u64::MAX).unwrap();
        assert!(capped.truncated && capped.text.len() as u64 <= MAX_LOG_BYTES);
    }

    #[test]
    fn refuses_paths_that_leave_the_run_directory() {
        let (t, p) = project();
        put(&p, "sim", "20261101-090000", true, "x\n");
        std::fs::write(t.path().join("secret.txt"), "secret").unwrap();
        for (op, id) in [
            ("..", "20261101-090000"),
            ("sim", ".."),
            ("sim", "../../../secret"),
            ("sim/..", "x"),
            ("sim", "a/b"),
            ("sim", "a\\b"),
            ("", "x"),
            ("sim", ""),
        ] {
            assert!(read_log(p.root(), op, id, 100).is_err(), "{op:?} {id:?}");
        }
        let abs = t.path().join("secret.txt").to_string_lossy().into_owned();
        assert!(read_log(p.root(), &abs, "x", 100).is_err());
        assert!(read_log(p.root(), "sim", &abs, 100).is_err());
        assert!(
            read_log(p.root(), "sim", "20991231-000000", 100).is_err(),
            "missing run"
        );
    }
}
