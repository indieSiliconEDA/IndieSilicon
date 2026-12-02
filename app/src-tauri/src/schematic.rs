//! Backend of the schematic viewer. Thin wrappers over `indie-core` (ADR-001):
//! `Workspace::schematic` (an RTL-level Yosys pass, see `indie-core/src/schematic.rs`) and
//! `indie_core::schematic::load`.
//!
//! `schematic_generate` opens a fresh `Workspace` (so edits to `indie.toml` apply), runs the pass
//! as run `run_id` (cancellable with `schematic_cancel`, which kills Yosys' process tree) and
//! returns the run record together with the parsed netlist and source index.
//!
//! The pure function `generate` holds the logic and is unit tested below without Tauri.

use std::path::Path;
use std::sync::Arc;

use indie_core::schematic::{self, SchematicData};
use indie_core::{RunRecord, Workspace};
use serde::Serialize;
use tauri::State;

use crate::ops::ActiveRuns;

/// Managed state: the cancel tokens of the schematic runs in flight.
#[derive(Default)]
pub struct SchematicState {
    runs: Arc<ActiveRuns>,
}

/// The record of a schematic run and, when it produced a netlist, its data.
#[derive(Debug, Serialize)]
pub struct Generated {
    pub record: RunRecord,
    pub data: Option<SchematicData>,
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

/// Runs the pass as `run_id`. An `Err` means it could not run at all (no Yosys, no sources, a
/// bad run id); a record with `ok == false` means it ran and failed (`data` is then `None`).
pub fn generate(ws: &Workspace, runs: &ActiveRuns, run_id: &str) -> Result<Generated, String> {
    let cancel = runs.start(run_id).map_err(|e| err_chain(&e))?;
    let result = ws.schematic(cancel, &|_| {});
    runs.finish(run_id);
    let record = result.map_err(|e| err_chain(&e))?;
    let data = if record.ok {
        Some(schematic::load(&record.run_dir).map_err(|e| err_chain(&e))?)
    } else {
        None
    };
    Ok(Generated { record, data })
}

/// Runs the RTL-level Yosys pass and returns the record plus the parsed netlist.
#[tauri::command]
pub async fn schematic_generate(
    state: State<'_, SchematicState>,
    root: String,
    run_id: String,
) -> Result<Generated, String> {
    let runs = state.runs.clone();
    blocking(move || {
        let ws = Workspace::open(Path::new(&root)).map_err(|e| err_chain(&e))?;
        generate(&ws, &runs, &run_id)
    })
    .await
}

/// Cancels a run started here; Yosys' process tree is killed. False when it already finished.
#[tauri::command]
pub fn schematic_cancel(state: State<'_, SchematicState>, run_id: String) -> bool {
    state.runs.cancel(&run_id)
}

#[cfg(test)]
mod checks {
    use std::path::PathBuf;
    use std::sync::Arc;

    use indie_core::Toolchain;
    use indie_exec::NativeBackend;

    use super::*;

    fn empty_toolchain() -> Toolchain {
        Toolchain::new(
            Arc::new(NativeBackend::with_search_dirs(vec![])),
            None,
            Default::default(),
        )
    }

    fn project(dir: &Path, toolchain: Toolchain) -> Workspace {
        indie_project::templates::create(dir, "demo", "counter").unwrap();
        Workspace::with_toolchain(indie_project::Project::load(dir).unwrap(), toolchain)
    }

    #[test]
    fn a_missing_yosys_is_an_error_and_frees_the_run_id() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project(&tmp.path().join("p"), empty_toolchain());
        let runs = ActiveRuns::default();
        let err = generate(&ws, &runs, "sch-1").unwrap_err();
        assert!(err.contains("yosys"), "{err}");
        assert!(runs.start("sch-1").is_ok(), "the id is free again");
    }

    #[test]
    fn bad_and_duplicate_run_ids_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project(&tmp.path().join("p"), empty_toolchain());
        let runs = ActiveRuns::default();
        assert!(
            generate(&ws, &runs, "../x")
                .unwrap_err()
                .contains("invalid run id")
        );
        runs.start("busy").unwrap();
        assert!(
            generate(&ws, &runs, "busy")
                .unwrap_err()
                .contains("already active")
        );
    }

    // ---- fixtures shared with the TypeScript tests ---------------------------------------
    //
    // `counter.netlist.json` and `wrap.netlist.json` in app/src/features/schematic/fixtures/ are
    // real `write_json` output of the schematic pass (the counter template, and a wrapper that
    // instantiates it; see docs/status/5C-schematic.md for the commands). The `*.index.json`
    // files are what `schematic::index` makes of them; this test checks they have not drifted,
    // and the Vitest suite parses the same files. Regenerate the indexes with
    // `UPDATE_FIXTURES=1 cargo test -p indie-app schematic::checks::fixture`.

    fn fixtures_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/features/schematic/fixtures")
    }

    fn check_index_fixture(netlist_file: &str, index_file: &str) {
        let text = std::fs::read_to_string(fixtures_dir().join(netlist_file)).unwrap();
        let netlist: serde_json::Value = serde_json::from_str(&text).unwrap();
        let actual = serde_json::to_value(schematic::index(&netlist).unwrap()).unwrap();
        check_fixture(index_file, &actual);
    }

    fn check_fixture(index_file: &str, actual: &serde_json::Value) {
        let path = fixtures_dir().join(index_file);
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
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
            "{index_file} drifted from the Rust type; regenerate with UPDATE_FIXTURES=1 and update features/schematic/types.ts"
        );
    }

    #[test]
    fn fixture_index_of_the_counter() {
        check_index_fixture("counter.netlist.json", "counter.index.json");
    }

    #[test]
    fn fixture_index_of_the_wrapper() {
        check_index_fixture("wrap.netlist.json", "wrap.index.json");
    }

    /// The whole response of `schematic_generate`, as the bridge parses it: a run record and the
    /// counter's netlist. Only the record's start time (it carries the machine's UTC offset) and
    /// the paths are pinned.
    #[test]
    fn fixture_generated_response() {
        let text = std::fs::read_to_string(fixtures_dir().join("counter.netlist.json")).unwrap();
        let netlist: serde_json::Value = serde_json::from_str(&text).unwrap();
        let record = RunRecord {
            op: "schematic".into(),
            ok: true,
            summary: "1 module(s), 4 cell(s)".into(),
            run_dir: PathBuf::from("/proj/runs/schematic/20261127-100000"),
            started: chrono::DateTime::parse_from_rfc3339("2026-11-27T10:00:00+00:00")
                .unwrap()
                .with_timezone(&chrono::Local),
            duration_ms: 60,
            commands: vec![],
            diagnostics: vec![],
            metrics: serde_json::json!({}),
            artifacts: vec![PathBuf::from(
                "/proj/runs/schematic/20261127-100000/schematic.json",
            )],
        };
        let generated = Generated {
            record,
            data: Some(SchematicData {
                index: schematic::index(&netlist).unwrap(),
                netlist,
            }),
        };
        let mut v = serde_json::to_value(&generated).unwrap();
        v["record"]["started"] = "2026-11-27T10:00:00+00:00".into();
        check_fixture("generated.json", &v);
    }

    #[test]
    #[ignore = "needs yosys (PATH, INDIE_TOOL_PATH or INDIE_OSS_CAD_SUITE)"]
    fn generate_runs_yosys_and_returns_the_netlist() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project(&tmp.path().join("p"), Toolchain::detect(Default::default()));
        let runs = ActiveRuns::default();
        let g = generate(&ws, &runs, "sch-real").unwrap();
        assert!(g.record.ok, "{:#?}", g.record);
        let data = g.data.unwrap();
        assert_eq!(data.index.top.as_deref(), Some("counter"));
        assert!(data.index.modules[0].cells.iter().any(|c| c.kind == "$add"));
    }
}
