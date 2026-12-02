//! Backend of source <-> waveform cross-probing. Thin wrappers over `indie-core`'s
//! `hierarchy` module (ADR-001): slang elaborates the design, `indie_core::hierarchy` turns
//! the dump into an index, and these commands build it and answer queries from it.
//!
//! The index lives in the project's `runs/hierarchy/<ts>/hierarchy.json`. `crossprobe_build`
//! makes a fresh one when the sources changed (cancellable with `crossprobe_cancel`, which
//! kills slang's process tree); the query commands read the cached index and never run a tool.
//! Like the agent's, none of these commands is in an allowlist: they are for the UI.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use indie_core::hierarchy::{
    self, Connections, FindQuery, FindResult, HierarchyOptions, Loaded, SignalHit,
};
use indie_core::{RunRecord, Workspace};
use serde::Serialize;
use tauri::State;

use crate::ops::ActiveRuns;

struct Cached {
    root: PathBuf,
    loaded: Arc<Loaded>,
}

#[derive(Default)]
struct Inner {
    runs: ActiveRuns,
    cache: Mutex<Option<Cached>>,
}

/// Managed state: the cancel tokens of builds in flight and the index queries answer from.
/// Cloning shares it, so a clone can move into a blocking task.
#[derive(Default, Clone)]
pub struct CrossprobeState(Arc<Inner>);

/// What the UI shows about the index.
#[derive(Debug, Serialize, PartialEq)]
pub struct Status {
    /// An index exists to answer queries from.
    pub available: bool,
    /// A source changed after it was built.
    pub stale: bool,
    /// The newest build failed (the design has errors); `available` then refers to the last
    /// good index.
    pub newer_failure: Option<String>,
    pub run_dir: Option<PathBuf>,
    pub tops: Vec<String>,
    pub instances: usize,
    pub signals: usize,
}

/// The result of `crossprobe_build`: the status afterwards, plus the record when slang ran.
#[derive(Debug, Serialize)]
pub struct Built {
    pub status: Status,
    pub record: Option<RunRecord>,
}

fn err_chain(e: &anyhow::Error) -> String {
    format!("{e:#}")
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

fn status_of(loaded: Option<&Loaded>) -> Status {
    match loaded {
        Some(l) => Status {
            available: true,
            stale: l.stale,
            newer_failure: l.newer_failure.clone(),
            run_dir: Some(l.run_dir.clone()),
            tops: l.index.tops.clone(),
            instances: l.index.instances.len(),
            signals: l.index.signal_count(),
        },
        None => Status {
            available: false,
            stale: false,
            newer_failure: None,
            run_dir: None,
            tops: Vec::new(),
            instances: 0,
            signals: 0,
        },
    }
}

impl CrossprobeState {
    fn store(&self, root: &Path, loaded: Option<Loaded>) -> Option<Arc<Loaded>> {
        let loaded = loaded.map(Arc::new);
        let mut c = self.0.cache.lock().unwrap_or_else(|e| e.into_inner());
        *c = loaded.clone().map(|loaded| Cached {
            root: root.to_path_buf(),
            loaded,
        });
        loaded
    }

    /// The cached index of `root`, read from disk the first time.
    fn index(&self, root: &Path) -> Result<Arc<Loaded>, String> {
        {
            let c = self.0.cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(c) = c.as_ref().filter(|c| c.root == root) {
                return Ok(c.loaded.clone());
            }
        }
        let project = indie_project::Project::discover(root).map_err(|e| e.to_string())?;
        let loaded = hierarchy::latest_in(&project);
        self.store(root, loaded).ok_or_else(|| {
            "the design has not been elaborated yet: build the index first (indie hierarchy)"
                .to_string()
        })
    }
}

/// Builds the index when it is missing, stale or `force`d, and caches the result.
pub fn build(
    state: &CrossprobeState,
    ws: &Workspace,
    run_id: &str,
    force: bool,
) -> Result<Built, String> {
    let cancel = state.0.runs.start(run_id).map_err(|e| err_chain(&e))?;
    let result = ws.ensure_hierarchy(&HierarchyOptions::default(), force, cancel, &|_| {});
    state.0.runs.finish(run_id);
    let (loaded, record) = result.map_err(|e| err_chain(&e))?;
    let status = status_of(loaded.as_ref());
    state.store(ws.project.root(), loaded);
    Ok(Built { status, record })
}

/// Re-reads the newest index from disk (a build elsewhere, the CLI) without building.
pub fn refresh(state: &CrossprobeState, root: &Path) -> Result<Status, String> {
    let project = indie_project::Project::discover(root).map_err(|e| e.to_string())?;
    let loaded = hierarchy::latest_in(&project);
    let status = status_of(loaded.as_ref());
    state.store(root, loaded);
    Ok(status)
}

pub fn find(
    state: &CrossprobeState,
    root: &Path,
    name: &str,
    file: Option<&str>,
    line: Option<u32>,
) -> Result<FindResult, String> {
    let l = state.index(root)?;
    Ok(l.index.find(&FindQuery { name, file, line }))
}

pub fn resolve_path(
    state: &CrossprobeState,
    root: &Path,
    path: &str,
) -> Result<Vec<SignalHit>, String> {
    Ok(state.index(root)?.index.find_path(path))
}

pub fn connections(
    state: &CrossprobeState,
    root: &Path,
    path: &str,
) -> Result<Option<Connections>, String> {
    let l = state.index(root)?;
    Ok(l.index.connections(path, Some(root)))
}

/// Builds the index (or reuses the current one). `force` rebuilds even when it is current.
#[tauri::command]
pub async fn crossprobe_build(
    state: State<'_, CrossprobeState>,
    root: String,
    run_id: String,
    force: bool,
) -> Result<Built, String> {
    let st = state.inner().clone();
    blocking(move || {
        let ws = Workspace::open(Path::new(&root)).map_err(|e| err_chain(&e))?;
        build(&st, &ws, &run_id, force)
    })
    .await
}

/// Cancels a build started here; slang's process tree is killed. False when it finished.
#[tauri::command]
pub fn crossprobe_cancel(state: State<'_, CrossprobeState>, run_id: String) -> bool {
    state.0.runs.cancel(&run_id)
}

/// The index on disk, without building.
#[tauri::command]
pub async fn crossprobe_status(
    state: State<'_, CrossprobeState>,
    root: String,
) -> Result<Status, String> {
    let st = state.inner().clone();
    blocking(move || refresh(&st, Path::new(&root))).await
}

/// The signals an identifier can mean; one per instance of the module that declares it.
#[tauri::command]
pub async fn crossprobe_find(
    state: State<'_, CrossprobeState>,
    root: String,
    name: String,
    file: Option<String>,
    line: Option<u32>,
) -> Result<FindResult, String> {
    let st = state.inner().clone();
    blocking(move || find(&st, Path::new(&root), &name, file.as_deref(), line)).await
}

/// The signals a waveform's hierarchical name stands for (usually one).
#[tauri::command]
pub async fn crossprobe_resolve_path(
    state: State<'_, CrossprobeState>,
    root: String,
    path: String,
) -> Result<Vec<SignalHit>, String> {
    let st = state.inner().clone();
    blocking(move || resolve_path(&st, Path::new(&root), &path)).await
}

/// Drivers and loads of the signal at an exact hierarchical path.
#[tauri::command]
pub async fn crossprobe_connections(
    state: State<'_, CrossprobeState>,
    root: String,
    path: String,
) -> Result<Option<Connections>, String> {
    let st = state.inner().clone();
    blocking(move || connections(&st, Path::new(&root), &path)).await
}

#[cfg(test)]
mod checks {
    use std::sync::Arc;

    use indie_core::Toolchain;
    use indie_core::hierarchy::{HierarchyIndex, INDEX_FILE};
    use indie_exec::NativeBackend;

    use super::*;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/indie-core/tests/fixtures/hier")
    }

    /// A project whose `runs/hierarchy` already holds an index made from the real slang dump
    /// of the 3-level fixture (no slang needed).
    fn project_with_index(dir: &Path, toolchain: Toolchain) -> Workspace {
        std::fs::create_dir_all(dir.join("rtl")).unwrap();
        for f in ["leaf.v", "mid.v", "top.v"] {
            std::fs::copy(fixtures().join("rtl").join(f), dir.join("rtl").join(f)).unwrap();
        }
        std::fs::write(
            dir.join("indie.toml"),
            "[project]\nname = \"h3\"\ntop = \"top\"\n\n[sources]\nrtl = [\"rtl/*.v\"]\n",
        )
        .unwrap();
        let ast: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(fixtures().join("ast_3level.json")).unwrap(),
        )
        .unwrap();
        let index = HierarchyIndex::from_ast(&ast, dir).unwrap();
        let run = dir.join("runs/hierarchy/20261127-100000");
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(run.join(INDEX_FILE), serde_json::to_string(&index).unwrap()).unwrap();
        std::fs::write(run.join("run.json"), r#"{"ok":true,"summary":"x"}"#).unwrap();
        Workspace::with_toolchain(indie_project::Project::load(dir).unwrap(), toolchain)
    }

    fn no_tools() -> Toolchain {
        Toolchain::new(
            Arc::new(NativeBackend::with_search_dirs(vec![])),
            None,
            Default::default(),
        )
    }

    #[test]
    fn queries_without_an_index_say_what_to_do() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project_with_index(&tmp.path().join("p"), no_tools());
        std::fs::remove_dir_all(ws.project.root().join("runs")).unwrap();
        let st = CrossprobeState::default();
        let err = find(&st, ws.project.root(), "q", None, None).unwrap_err();
        assert!(err.contains("not been elaborated"), "{err}");
        assert!(!refresh(&st, ws.project.root()).unwrap().available);
    }

    #[test]
    fn find_resolve_and_connections_read_the_cached_index() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project_with_index(&tmp.path().join("p"), no_tools());
        let root = ws.project.root();
        let st = CrossprobeState::default();

        let status = refresh(&st, root).unwrap();
        assert!(status.available);
        assert_eq!(status.instances, 4);
        assert_eq!(status.tops, ["top"]);

        let r = find(&st, root, "q", Some("rtl/leaf.v"), Some(10)).unwrap();
        let paths: Vec<_> = r.hits.iter().map(|h| h.path.as_str()).collect();
        assert_eq!(paths, ["top.u_mid.u_a.q", "top.u_mid.u_b.q"]);

        let hits = resolve_path(&st, root, "tb.dut.u_mid.u_b.q").unwrap();
        assert_eq!(hits[0].decl.file, "rtl/leaf.v");

        let c = connections(&st, root, "top.u_mid.u_a.q").unwrap().unwrap();
        assert_eq!(c.drivers[0].text.as_deref(), Some("q <= next;"));
        assert!(connections(&st, root, "top.nope").unwrap().is_none());
    }

    #[test]
    fn a_missing_slang_is_an_error_and_frees_the_run_id() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project_with_index(&tmp.path().join("p"), no_tools());
        std::fs::write(
            ws.project.root().join("rtl/top.v"),
            "// edited\nmodule top(input clk, input en, output [3:0] result);\nendmodule\n",
        )
        .unwrap();
        let st = CrossprobeState::default();
        // Forced, so slang is needed even though an index exists.
        let err = build(&st, &ws, "xp-1", true).unwrap_err();
        assert!(err.contains("slang"), "{err}");
        assert!(st.0.runs.start("xp-1").is_ok(), "the id is free again");
    }

    #[test]
    fn a_current_index_is_reused_without_running_anything() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project_with_index(&tmp.path().join("p"), no_tools());
        // The index is newer than the sources only if it is written after them.
        std::thread::sleep(std::time::Duration::from_millis(30));
        let run = ws.project.root().join("runs/hierarchy/20261127-100000");
        let text = std::fs::read_to_string(run.join(INDEX_FILE)).unwrap();
        std::fs::write(run.join(INDEX_FILE), text).unwrap();
        let st = CrossprobeState::default();
        let built = build(&st, &ws, "xp-2", false).unwrap();
        assert!(built.record.is_none(), "nothing ran");
        assert!(built.status.available && !built.status.stale);
    }

    #[test]
    fn bad_run_ids_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project_with_index(&tmp.path().join("p"), no_tools());
        let st = CrossprobeState::default();
        assert!(
            build(&st, &ws, "../x", false)
                .unwrap_err()
                .contains("invalid run id")
        );
    }
    // ---- fixtures shared with the TypeScript tests --------------------------------------
    //
    // The JSON in app/src/features/crossprobe/fixtures/ is what these commands return for the
    // 3-level fixture design; the Vitest suite parses the same files, so a change to the Rust
    // types fails here until the fixtures are regenerated and `types.ts`/`parse.ts` follow:
    //   UPDATE_FIXTURES=1 cargo test -p indie-app crossprobe::checks::fixture

    fn check_fixture(name: &str, actual: &serde_json::Value) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../src/features/crossprobe/fixtures")
            .join(name);
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mut out = serde_json::to_string_pretty(actual).unwrap();
            out.push('\n');
            std::fs::write(&path, out).unwrap();
            return;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
            panic!(
                "missing fixture {}: {e}. Run with UPDATE_FIXTURES=1.",
                path.display()
            )
        });
        let expected: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            actual, &expected,
            "{name} drifted; regenerate with UPDATE_FIXTURES=1"
        );
    }

    #[test]
    fn fixture_responses_of_the_commands() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project_with_index(&tmp.path().join("p"), no_tools());
        let root = ws.project.root();
        let st = CrossprobeState::default();

        let mut status = serde_json::to_value(refresh(&st, root).unwrap()).unwrap();
        status["run_dir"] = "/proj/runs/hierarchy/20261127-100000".into();
        check_fixture("status.json", &status);

        let found = find(&st, root, "q", Some("rtl/leaf.v"), Some(10)).unwrap();
        check_fixture("find.json", &serde_json::to_value(found).unwrap());

        let hits = resolve_path(&st, root, "tb.dut.u_mid.u_b.q").unwrap();
        check_fixture("resolve.json", &serde_json::to_value(hits).unwrap());

        let c = connections(&st, root, "top.u_mid.u_a.q").unwrap();
        check_fixture("connections_q.json", &serde_json::to_value(c).unwrap());
        let c = connections(&st, root, "top.u_mid.u_b.en").unwrap();
        check_fixture("connections_en.json", &serde_json::to_value(c).unwrap());
    }
}
