//! Backend of the Test Explorer and the coverage view. Thin wrappers over `indie-core`
//! (ADR-001): `Workspace::list_tests`, `Workspace::test`, `Workspace::sim_with` and the
//! `coverage.json` a coverage run leaves in its run directory.
//!
//! Every command takes the project `root` (like the agent and waveform commands) and opens a
//! fresh `Workspace`: edits to `indie.toml` and changed tool settings are picked up on the next
//! call, and nothing here shares state with the toolbar's runs except the process. Runs are
//! cancellable by id (`tests_cancel`); the whole process tree is killed by the core.
//!
//! The pure functions (`listing`, `execute`, `load_coverage`) hold the logic and are unit
//! tested below without Tauri; the `#[tauri::command]` functions only add the blocking pool and
//! the event stream (`indie:tests-event`, one core `Event` per message, tagged with the run id).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use indie_core::sim::SimOptions;
use indie_core::test::TestRequest;
use indie_core::{CancelToken, Event, RunRecord, Workspace};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};

use crate::ops::ActiveRuns;

/// Tauri event carrying one streamed core event of a test or coverage run.
pub const TESTS_EVENT: &str = "indie:tests-event";

/// Managed state: the cancel tokens of the runs started from the Test Explorer.
#[derive(Default)]
pub struct TestsState {
    runs: Arc<ActiveRuns>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TestsEventPayload {
    pub run_id: String,
    pub event: Event,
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

// ---- listing ----------------------------------------------------------------------------

/// The plain testbench of `[sim]`, shown as one test entry.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SimEntry {
    pub top: String,
    pub simulator: String,
    pub testbench: Vec<String>,
    /// `[sim] coverage`: the plain run collects coverage too.
    pub coverage: bool,
}

/// What the explorer shows. Both parts are optional: a project may have cocotb tests, a plain
/// testbench, both or neither.
#[derive(Debug, Clone, Serialize)]
pub struct Listing {
    /// `{modules, tests}` of `Workspace::list_tests`, or null.
    pub cocotb: Option<serde_json::Value>,
    /// Why there are no cocotb tests (no `[test]` section, no module matched, ...).
    pub cocotb_note: Option<String>,
    pub sim: Option<SimEntry>,
}

pub fn listing(ws: &Workspace) -> Listing {
    let (cocotb, cocotb_note) = if ws.project.manifest.test.is_none() {
        (
            None,
            Some("No [test] section in indie.toml (add `[test]` to use cocotb tests).".to_string()),
        )
    } else {
        match ws.list_tests() {
            Ok(l) => match serde_json::to_value(&l) {
                Ok(v) => (Some(v), None),
                Err(e) => (None, Some(e.to_string())),
            },
            Err(e) => (None, Some(err_chain(&e))),
        }
    };
    let sim = ws.project.manifest.sim.as_ref().map(|s| SimEntry {
        top: s.top.clone(),
        simulator: serde_json::to_value(s.simulator)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default(),
        testbench: s.testbench.clone(),
        coverage: s.coverage,
    });
    Listing {
        cocotb,
        cocotb_note,
        sim,
    }
}

// ---- running ----------------------------------------------------------------------------

/// What to run.
#[derive(Debug, Clone)]
pub enum Job {
    /// cocotb tests: `names` empty = all.
    Cocotb {
        names: Vec<String>,
        seed: Option<u64>,
        waves: bool,
    },
    /// The `[sim]` testbench, optionally with coverage.
    Sim { coverage: bool },
}

/// Opens the project and, for "Run with waveform", turns `[test] waves` on for this run only
/// (nothing is written to `indie.toml`).
fn open_workspace(root: &Path, job: &Job) -> Result<Workspace, String> {
    let mut ws = Workspace::open(root).map_err(|e| err_chain(&e))?;
    if let Job::Cocotb { waves: true, .. } = job {
        match ws.project.manifest.test.as_mut() {
            Some(t) => t.waves = true,
            None => return Err("no [test] section in indie.toml".to_string()),
        }
    }
    Ok(ws)
}

/// Runs `job` as run `run_id`. `emit` receives every streamed event. An `Err` means the
/// operation could not run at all; a record with `ok == false` means it ran and failed.
pub fn execute(
    ws: &Workspace,
    runs: &ActiveRuns,
    run_id: &str,
    job: &Job,
    emit: &(dyn Fn(TestsEventPayload) + Sync),
) -> Result<RunRecord, String> {
    let cancel: CancelToken = runs.start(run_id).map_err(|e| err_chain(&e))?;
    let sink = |event: &Event| {
        emit(TestsEventPayload {
            run_id: run_id.to_string(),
            event: event.clone(),
        })
    };
    let result = match job {
        Job::Cocotb { names, seed, .. } => ws.test(
            &TestRequest {
                names: names.clone(),
                seed: *seed,
            },
            cancel,
            &sink,
        ),
        Job::Sim { coverage } => ws.sim_with(
            SimOptions {
                coverage: if *coverage { Some(true) } else { None },
            },
            cancel,
            &sink,
        ),
    };
    runs.finish(run_id);
    result.map_err(|e| err_chain(&e))
}

// ---- coverage ---------------------------------------------------------------------------

/// Coverage of one file for the gutter: the instrumented lines that were hit and missed.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FileReport {
    /// Absolute host path.
    pub path: String,
    pub line_pct: f64,
    pub hit: Vec<u32>,
    pub miss: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CoverageReport {
    /// The run directory the numbers come from (the newest `runs/sim/*` with a coverage.json).
    pub run_dir: String,
    pub total_pct: f64,
    pub files: Vec<FileReport>,
}

/// The on-disk shape written by `indie_tools::coverage::Coverage` (only what we read).
#[derive(Deserialize)]
struct StoredCoverage {
    files: Vec<StoredFile>,
    total_pct: f64,
}

#[derive(Deserialize)]
struct StoredFile {
    path: PathBuf,
    lines: BTreeMap<u32, u64>,
    line_pct: f64,
}

/// Reads the newest `runs/sim/<timestamp>/coverage.json` under `runs_dir`. Run directory names
/// are timestamps, so the name order is the time order. `None` when no run collected coverage.
pub fn load_coverage(runs_dir: &Path) -> Result<Option<CoverageReport>, String> {
    let sim_dir = runs_dir.join("sim");
    let Ok(rd) = std::fs::read_dir(&sim_dir) else {
        return Ok(None);
    };
    let mut dirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    for dir in dirs.into_iter().rev() {
        let json = dir.join("coverage.json");
        if !json.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&json)
            .map_err(|e| format!("reading {}: {e}", json.display()))?;
        let stored: StoredCoverage = serde_json::from_str(&text)
            .map_err(|e| format!("{} is not a coverage report: {e}", json.display()))?;
        let files = stored
            .files
            .into_iter()
            .map(|f| {
                let (hit, miss) = f.lines.iter().fold(
                    (Vec::new(), Vec::new()),
                    |(mut hit, mut miss), (line, count)| {
                        if *count > 0 {
                            hit.push(*line);
                        } else {
                            miss.push(*line);
                        }
                        (hit, miss)
                    },
                );
                FileReport {
                    path: f.path.to_string_lossy().into_owned(),
                    line_pct: f.line_pct,
                    hit,
                    miss,
                }
            })
            .collect();
        return Ok(Some(CoverageReport {
            run_dir: dir.to_string_lossy().into_owned(),
            total_pct: stored.total_pct,
            files,
        }));
    }
    Ok(None)
}

// ---- Tauri commands ---------------------------------------------------------------------

/// The cocotb tests and the plain testbench of the project at `root`. Nothing runs.
#[tauri::command]
pub async fn tests_list(root: String) -> Result<Listing, String> {
    blocking(move || {
        let ws = Workspace::open(Path::new(&root)).map_err(|e| err_chain(&e))?;
        Ok(listing(&ws))
    })
    .await
}

async fn run_job(
    app: AppHandle,
    runs: Arc<ActiveRuns>,
    root: String,
    run_id: String,
    job: Job,
) -> Result<RunRecord, String> {
    blocking(move || {
        let ws = open_workspace(Path::new(&root), &job)?;
        let emit = move |payload: TestsEventPayload| {
            let _ = app.emit(TESTS_EVENT, payload);
        };
        execute(&ws, &runs, &run_id, &job, &emit)
    })
    .await
}

/// Runs cocotb tests (`names` empty = all). `waves` dumps a waveform for this run only.
#[tauri::command]
pub async fn tests_run(
    app: AppHandle,
    state: State<'_, TestsState>,
    root: String,
    names: Vec<String>,
    seed: Option<u64>,
    waves: bool,
    run_id: String,
) -> Result<RunRecord, String> {
    run_job(
        app,
        state.runs.clone(),
        root,
        run_id,
        Job::Cocotb { names, seed, waves },
    )
    .await
}

/// Runs the `[sim]` testbench; `coverage` collects coverage (Verilator only).
#[tauri::command]
pub async fn tests_run_sim(
    app: AppHandle,
    state: State<'_, TestsState>,
    root: String,
    coverage: bool,
    run_id: String,
) -> Result<RunRecord, String> {
    run_job(app, state.runs.clone(), root, run_id, Job::Sim { coverage }).await
}

/// Cancels a run started here; its process tree is killed. False when it already finished.
#[tauri::command]
pub fn tests_cancel(state: State<'_, TestsState>, run_id: String) -> bool {
    state.runs.cancel(&run_id)
}

/// Coverage of the newest simulation run that collected it, for the gutter and the tree.
#[tauri::command]
pub async fn coverage_latest(root: String) -> Result<Option<CoverageReport>, String> {
    blocking(move || {
        let project =
            indie_project::Project::discover(Path::new(&root)).map_err(|e| format!("{e}"))?;
        load_coverage(&project.runs_dir())
    })
    .await
}

#[cfg(test)]
mod checks {
    use std::sync::Mutex;

    use indie_core::Toolchain;
    use indie_exec::NativeBackend;

    use super::*;

    fn project(dir: &Path, template: &str, toolchain: Toolchain) -> Workspace {
        indie_project::templates::create(dir, "demo", template).unwrap();
        Workspace::with_toolchain(indie_project::Project::load(dir).unwrap(), toolchain)
    }

    fn empty_toolchain() -> Toolchain {
        Toolchain::new(
            Arc::new(NativeBackend::with_search_dirs(vec![])),
            None,
            Default::default(),
        )
    }

    #[test]
    fn a_cocotb_project_lists_its_tests_with_file_and_line() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project(&tmp.path().join("p"), "counter_cocotb", empty_toolchain());
        let l = listing(&ws);
        let cocotb = l.cocotb.expect("tests are listed without Python");
        let names: Vec<_> = cocotb["tests"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            names,
            [
                "reset_clears_count",
                "counts_up_when_enabled",
                "holds_when_disabled"
            ]
        );
        let first = &cocotb["tests"][0];
        assert_eq!(first["module"], "test_counter");
        assert!(first["line"].as_u64().unwrap() > 0);
        assert!(first["file"].as_str().unwrap().ends_with("test_counter.py"));
        assert!(l.cocotb_note.is_none());
    }

    #[test]
    fn a_plain_project_shows_the_testbench_as_one_entry_and_explains_the_missing_cocotb() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project(&tmp.path().join("p"), "counter", empty_toolchain());
        let l = listing(&ws);
        assert!(l.cocotb.is_none());
        assert!(l.cocotb_note.unwrap().contains("[test]"));
        let sim = l.sim.expect("[sim] becomes one entry");
        assert_eq!(sim.top, "tb_counter");
        assert_eq!(sim.simulator, "icarus");
        assert!(!sim.testbench.is_empty());
    }

    #[test]
    fn a_cocotb_project_without_a_sim_section_has_no_sim_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project(&tmp.path().join("p"), "counter_cocotb", empty_toolchain());
        assert!(ws.project.manifest.sim.is_none(), "template changed");
        assert!(listing(&ws).sim.is_none());
    }

    #[test]
    fn runs_that_cannot_start_return_an_error_and_free_the_run_id() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project(&tmp.path().join("p"), "counter_cocotb", empty_toolchain());
        let runs = ActiveRuns::default();
        let emit = |_: TestsEventPayload| {};
        let job = Job::Cocotb {
            names: vec![],
            seed: None,
            waves: false,
        };
        let e = execute(&ws, &runs, "t1", &job, &emit).unwrap_err();
        assert!(!e.is_empty());
        assert!(
            runs.start("t1").is_ok(),
            "the id is free after a failed start"
        );
        runs.finish("t1");

        let unknown = Job::Cocotb {
            names: vec!["nope".into()],
            seed: None,
            waves: false,
        };
        let e = execute(&ws, &runs, "t2", &unknown, &emit).unwrap_err();
        assert!(e.contains("no test named 'nope'"), "{e}");
        let e = execute(&ws, &runs, "bad id", &job, &emit).unwrap_err();
        assert!(e.contains("invalid run id"), "{e}");
    }

    #[test]
    fn coverage_without_verilator_is_refused_before_anything_runs() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project(&tmp.path().join("p"), "counter", empty_toolchain());
        let runs = ActiveRuns::default();
        let e = execute(
            &ws,
            &runs,
            "c1",
            &Job::Sim { coverage: true },
            &|_: TestsEventPayload| {},
        )
        .unwrap_err();
        assert!(
            e.contains("coverage needs Verilator, which was not found"),
            "{e}"
        );
        assert!(!ws.project.runs_dir().join("sim").exists());
    }

    #[test]
    fn waves_are_switched_on_for_the_run_only() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        project(&dir, "counter_cocotb", empty_toolchain());
        let job = Job::Cocotb {
            names: vec![],
            seed: None,
            waves: true,
        };
        let ws = open_workspace(&dir, &job).unwrap();
        assert!(ws.project.manifest.test.as_ref().unwrap().waves);
        let toml = std::fs::read_to_string(dir.join("indie.toml")).unwrap();
        // Only the commented sample mentions it: no live `waves` line was written.
        assert!(
            !toml.lines().any(|l| l.trim_start().starts_with("waves")),
            "indie.toml is not rewritten"
        );
        let plain = open_workspace(
            &dir,
            &Job::Cocotb {
                names: vec![],
                seed: None,
                waves: false,
            },
        )
        .unwrap();
        assert!(!plain.project.manifest.test.as_ref().unwrap().waves);
        // No [test] section: say so.
        let other = tmp.path().join("q");
        project(&other, "counter", empty_toolchain());
        assert!(open_workspace(&other, &job).unwrap_err().contains("[test]"));
    }

    fn write_coverage(runs: &Path, stamp: &str, path: &str, lines: &[(u32, u64)]) {
        let dir = runs.join("sim").join(stamp);
        std::fs::create_dir_all(&dir).unwrap();
        let map: BTreeMap<String, u64> = lines.iter().map(|(l, c)| (l.to_string(), *c)).collect();
        let hit = lines.iter().filter(|(_, c)| *c > 0).count() as f64;
        let json = serde_json::json!({
            "files": [{"path": path, "lines": map, "line_pct": 100.0 * hit / lines.len() as f64}],
            "total_pct": 100.0 * hit / lines.len() as f64,
        });
        std::fs::write(dir.join("coverage.json"), json.to_string()).unwrap();
    }

    #[test]
    fn coverage_comes_from_the_newest_run_that_has_it() {
        let tmp = tempfile::tempdir().unwrap();
        let runs = tmp.path().join("runs");
        assert_eq!(load_coverage(&runs).unwrap(), None, "no runs dir");
        write_coverage(&runs, "20261126-100000", "/p/rtl/old.v", &[(1, 1)]);
        write_coverage(
            &runs,
            "20261127-100000",
            "/p/rtl/counter.v",
            &[(6, 43), (7, 0), (9, 2)],
        );
        // A newer run without coverage (a plain sim) must not hide the older report.
        std::fs::create_dir_all(runs.join("sim/20261127-110000")).unwrap();
        let report = load_coverage(&runs).unwrap().unwrap();
        assert!(report.run_dir.ends_with("20261127-100000"));
        assert_eq!(report.files.len(), 1);
        let f = &report.files[0];
        assert_eq!(f.path, "/p/rtl/counter.v");
        assert_eq!(f.hit, [6, 9]);
        assert_eq!(f.miss, [7]);
        assert!((f.line_pct - 66.666).abs() < 0.01);
        assert!((report.total_pct - 66.666).abs() < 0.01);
    }

    #[test]
    fn a_broken_coverage_file_is_an_error_not_silence() {
        let tmp = tempfile::tempdir().unwrap();
        let runs = tmp.path().join("runs");
        let dir = runs.join("sim/20261127-100000");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("coverage.json"), "{not json").unwrap();
        assert!(load_coverage(&runs).unwrap_err().contains("coverage.json"));
    }

    // ---- fixtures shared with the TypeScript tests ---------------------------------------
    //
    // The JSON in app/src/features/tests/fixtures/ is written by these tests and parsed by the
    // Vitest suite, so a change on either side fails loudly. Regenerate with
    // `UPDATE_FIXTURES=1 cargo test -p indie-app tests::checks::fixture`.

    fn fixtures_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/features/tests/fixtures")
    }

    /// Machine-specific absolute paths made portable: `root` becomes `/proj`, slashes forward.
    fn portable(v: &mut serde_json::Value, root: &Path) {
        fn walk(v: &mut serde_json::Value, root: &str) {
            match v {
                serde_json::Value::String(s) => {
                    let unix = s.replace('\\', "/");
                    if let Some(rest) = unix.strip_prefix(root) {
                        *s = format!("/proj{rest}");
                    }
                }
                serde_json::Value::Array(a) => a.iter_mut().for_each(|x| walk(x, root)),
                serde_json::Value::Object(o) => o.values_mut().for_each(|x| walk(x, root)),
                _ => {}
            }
        }
        walk(v, &root.to_string_lossy().replace('\\', "/"));
    }

    fn check_fixture(name: &str, actual: &serde_json::Value) {
        let path = fixtures_dir().join(name);
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::create_dir_all(fixtures_dir()).unwrap();
            let mut text = serde_json::to_string_pretty(actual).unwrap();
            text.push('\n');
            std::fs::write(&path, text).unwrap();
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
            "{name} drifted from the Rust type; regenerate with UPDATE_FIXTURES=1 and update features/tests/types.ts"
        );
    }

    #[test]
    fn fixture_listing_of_the_counter_cocotb_template() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project(&tmp.path().join("p"), "counter_cocotb", empty_toolchain());
        let mut v = serde_json::to_value(listing(&ws)).unwrap();
        portable(&mut v, ws.project.root());
        check_fixture("listing.json", &v);
    }

    #[test]
    fn fixture_listing_of_a_plain_project() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project(&tmp.path().join("p"), "counter", empty_toolchain());
        let mut v = serde_json::to_value(listing(&ws)).unwrap();
        portable(&mut v, ws.project.root());
        check_fixture("listing_plain.json", &v);
    }

    /// `metrics.tests` as `Workspace::test` writes it, from a real cocotb 2.1 results.xml
    /// (3A's fixture of a failing assertion).
    #[test]
    fn fixture_metrics_of_a_failed_test() {
        let xml = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../crates/indie-tools/tests/fixtures/cocotb_results_mixed.xml"),
        )
        .unwrap();
        let results = indie_tools::cocotb::parse_results(&xml, &|p| PathBuf::from(p)).unwrap();
        let counts = indie_tools::cocotb::count(&results);
        let v = serde_json::json!({ "tests": results, "counts": counts });
        check_fixture("metrics_mixed.json", &v);
    }

    #[test]
    fn fixture_coverage_report() {
        let tmp = tempfile::tempdir().unwrap();
        let runs = tmp.path().join("runs");
        write_coverage(
            &runs,
            "20261127-100000",
            "/proj/rtl/counter.v",
            &[(6, 43), (7, 0), (9, 2)],
        );
        let mut v = serde_json::to_value(load_coverage(&runs).unwrap().unwrap()).unwrap();
        v["run_dir"] = "/proj/runs/sim/20261127-100000".into();
        check_fixture("coverage.json", &v);
    }

    // ---- real tools --------------------------------------------------------------------

    /// A Python with cocotb 2.x: `INDIE_PYTHON`, which the integrator's machine sets (for
    /// example the 3A worktree's `.scratch/venv314/Scripts/python.exe`).
    fn cocotb_python() -> String {
        std::env::var("INDIE_PYTHON").expect("set INDIE_PYTHON to a Python with cocotb 2.x")
    }

    fn collect(events: &Mutex<Vec<TestsEventPayload>>) -> Vec<String> {
        events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|p| match &p.event {
                Event::Line { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    #[ignore = "needs Python with cocotb 2.x (INDIE_PYTHON) and iverilog"]
    fn counter_cocotb_runs_streams_progress_and_a_seeded_bug_fails_with_file_and_line() {
        let _ = cocotb_python();
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        let ws = project(
            &dir,
            "counter_cocotb",
            Toolchain::detect(Default::default()),
        );
        let runs = ActiveRuns::default();
        let events = Mutex::new(Vec::new());
        let emit = |p: TestsEventPayload| events.lock().unwrap().push(p);
        let all = Job::Cocotb {
            names: vec![],
            seed: Some(5),
            waves: false,
        };

        let record = execute(&ws, &runs, "all", &all, &emit).expect("tests should run");
        assert!(record.ok, "{}", record.summary);
        assert_eq!(record.metrics["counts"]["passed"], 3);
        assert_eq!(record.metrics["tests"].as_array().unwrap().len(), 3);
        // Live progress: cocotb prints these lines while it runs, and the UI parses them.
        let lines = collect(&events);
        assert!(
            lines
                .iter()
                .any(|l| l.contains("running test_counter.reset_clears_count (1/3)")),
            "{lines:#?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("test_counter.reset_clears_count passed")),
            "{lines:#?}"
        );
        assert!(runs.start("all").is_ok(), "the id is free again");
        runs.finish("all");

        // Seed a bug and run one test with waves.
        let rtl = dir.join("rtl/counter.v");
        let src = std::fs::read_to_string(&rtl).unwrap();
        assert!(src.contains("count + 1'b1"), "template changed: {src}");
        std::fs::write(&rtl, src.replace("count + 1'b1", "count + 2'd2")).unwrap();
        let job = Job::Cocotb {
            names: vec!["counts_up_when_enabled".into()],
            seed: None,
            waves: true,
        };
        let ws = open_workspace(&dir, &job).unwrap();
        let record = execute(&ws, &runs, "bug", &job, &|_| {}).expect("tests should run");
        assert!(!record.ok, "{}", record.summary);
        let tests = record.metrics["tests"].as_array().unwrap();
        assert_eq!(tests.len(), 1);
        assert_eq!(tests[0]["status"], "fail");
        assert!(
            tests[0]["file"]
                .as_str()
                .unwrap()
                .ends_with("test_counter.py")
        );
        assert!(tests[0]["line"].as_u64().unwrap() > 0);
        assert!(
            record
                .artifacts
                .iter()
                .any(|a| a.extension().is_some_and(|e| e == "fst" || e == "vcd")),
            "waves = true must leave a waveform: {:?}",
            record.artifacts
        );
        // The failing test's diagnostic is what the Problems panel will show.
        assert!(record.diagnostics.iter().any(|d| d.file.is_some()));
    }

    #[test]
    #[ignore = "needs iverilog + vvp"]
    fn the_plain_testbench_runs_as_one_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = project(
            &tmp.path().join("p"),
            "counter",
            Toolchain::detect(Default::default()),
        );
        let runs = ActiveRuns::default();
        let record = execute(&ws, &runs, "sim", &Job::Sim { coverage: false }, &|_| {}).unwrap();
        assert!(record.ok, "{}", record.summary);
        assert_eq!(record.op, "sim");
    }

    #[test]
    #[ignore = "needs Verilator (WSL) and takes a minute to build"]
    fn a_coverage_run_is_readable_for_the_gutter() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        let ws = project(&dir, "counter", Toolchain::detect(Default::default()));
        let toml = std::fs::read_to_string(dir.join("indie.toml")).unwrap();
        std::fs::write(
            dir.join("indie.toml"),
            toml.replace("simulator = \"icarus\"", "simulator = \"verilator\""),
        )
        .unwrap();
        let ws = Workspace::with_toolchain(
            indie_project::Project::load(ws.project.root()).unwrap(),
            Toolchain::detect(Default::default()),
        );
        let runs = ActiveRuns::default();
        let record = execute(&ws, &runs, "cov", &Job::Sim { coverage: true }, &|_| {}).unwrap();
        assert!(record.ok, "{}", record.summary);
        let report = load_coverage(&ws.project.runs_dir())
            .unwrap()
            .expect("coverage.json");
        let counter = report
            .files
            .iter()
            .find(|f| f.path.ends_with("counter.v"))
            .expect("counter.v is covered");
        assert!(!counter.hit.is_empty());
        assert!(report.files.iter().all(|f| !f.path.contains("tb_counter")));
    }
}
