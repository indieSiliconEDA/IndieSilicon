//! Backend of the signoff page. A thin wrapper over `indie_signoff::collect` and
//! `manufacturing_ready` (ADR-013, rule 3): the same numbers `indie signoff --json` prints,
//! with no logic of its own. Reads report files only; no tool runs, so nothing to cancel.

use std::path::{Path, PathBuf};

use indie_flow::rundir;
use indie_pdk::Catalog;
use indie_project::Project;
use indie_signoff::{Check, collect::collect, manufacturing_ready};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct SignoffReport {
    pub run_dir: PathBuf,
    pub pdk: String,
    /// `Fab`, `Fab (experimental)` or `Learning`.
    pub pdk_class: String,
    /// `PdkClass::is_manufacturable`: false means the page must never claim readiness.
    pub manufacturable: bool,
    /// `manufacturing_ready(..).ready`. Always false for a learning PDK.
    pub ready: bool,
    pub blockers: Vec<String>,
    pub notes: Vec<String>,
    pub checks: Vec<Check>,
}

/// `runs/flow/<name>` for the name in `runs/flow/latest` (as `indie signoff` does).
fn latest_run(project: &Project) -> Result<PathBuf, String> {
    let base = project.runs_dir().join(rundir::OP);
    let name = std::fs::read_to_string(base.join("latest"))
        .map_err(|_| "there is no flow run yet; run the flow first or enter a run directory")?;
    Ok(base.join(name.trim()))
}

/// `root` is the open project (None: `run_dir` and `pdk` must both be given).
pub fn report(
    root: Option<&Path>,
    run_dir: Option<&Path>,
    pdk: Option<&str>,
) -> Result<SignoffReport, String> {
    let project = root
        .map(Project::discover)
        .transpose()
        .map_err(|e| e.to_string());
    let run_dir = match (run_dir, &project) {
        (Some(d), _) => d.to_path_buf(),
        (None, Ok(Some(p))) => latest_run(p)?,
        (None, Ok(None)) => return Err("enter the flow run directory".into()),
        (None, Err(e)) => return Err(format!("{e}; enter the flow run directory")),
    };
    let pdk_name = match (pdk, &project) {
        (Some(n), _) if !n.trim().is_empty() => n.trim().to_string(),
        (_, Ok(Some(p))) => p
            .manifest
            .pdk
            .as_ref()
            .map(|p| p.name.clone())
            .ok_or("indie.toml has no [pdk] section; enter the PDK name")?,
        _ => return Err("enter the PDK name".into()),
    };
    let pdk = Catalog::embedded()
        .find(&pdk_name)
        .map_err(|e| e.to_string())?;
    let result = collect(&run_dir);
    let verdict = manufacturing_ready(&result, pdk.class);
    Ok(SignoffReport {
        run_dir,
        pdk: pdk.name.clone(),
        pdk_class: pdk.class.label().to_string(),
        manufacturable: pdk.class.is_manufacturable(),
        ready: verdict.ready,
        blockers: verdict.blockers,
        notes: verdict.notes,
        checks: result.checks,
    })
}

/// Parses the reports of a flow run. Empty `run_dir` = the latest run of the project; empty
/// `pdk` = `[pdk] name` of indie.toml.
#[tauri::command]
pub async fn signoff_collect(
    root: Option<String>,
    run_dir: Option<String>,
    pdk: Option<String>,
) -> Result<SignoffReport, String> {
    let dir = run_dir.filter(|d| !d.trim().is_empty()).map(PathBuf::from);
    tauri::async_runtime::spawn_blocking(move || {
        report(
            root.as_deref().map(Path::new),
            dir.as_deref(),
            pdk.as_deref(),
        )
    })
    .await
    .map_err(|e| format!("background task failed: {e}"))?
}

#[cfg(test)]
mod checks {
    use indie_signoff::CheckStatus;

    use super::*;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/indie-signoff/tests/fixtures")
            .join(name)
    }

    #[test]
    fn a_failing_run_is_not_ready_and_lists_blockers() {
        let r = report(None, Some(&fixture("librelane-fail")), Some("sky130")).unwrap();
        assert!(!r.ready && r.manufacturable);
        assert!(!r.blockers.is_empty());
        assert!(r.checks.iter().any(|c| c.status == CheckStatus::Fail));
    }

    #[test]
    fn a_learning_pdk_is_never_ready_and_not_manufacturable() {
        let r = report(None, Some(&fixture("librelane-clean")), Some("asap7")).unwrap();
        assert!(!r.ready && !r.manufacturable);
        assert_eq!(r.pdk_class, "Learning");
    }

    #[test]
    fn asks_for_what_is_missing() {
        assert!(report(None, None, Some("sky130")).is_err());
        assert!(report(None, Some(&fixture("librelane-clean")), None).is_err());
        assert!(report(None, Some(&fixture("librelane-clean")), Some("nope")).is_err());
    }

    /// The TS tests (`app/src/features/signoff`) parse these files, so a change in the shape
    /// of `SignoffReport` fails here first. Regenerate: `UPDATE_FIXTURES=1 cargo test -p indie-app signoff`.
    #[test]
    fn fixtures_match_the_typescript_ones() {
        let cases = [
            ("report_fail.json", "librelane-fail", "sky130"),
            ("report_clean.json", "librelane-clean", "sky130"),
            ("report_learning.json", "librelane-clean", "asap7"),
        ];
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/features/signoff/fixtures");
        for (file, run, pdk) in cases {
            let run_dir = dunce::canonicalize(fixture(run)).unwrap();
            let r = report(None, Some(&run_dir), Some(pdk)).unwrap();
            // Host paths differ per machine: pin the fixture folder.
            let host = run_dir
                .parent()
                .unwrap()
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            let json = serde_json::to_string_pretty(&r)
                .unwrap()
                .replace("\\\\", "/");
            let json = json.replace(&host, "/fixtures") + "\n";
            let path = dir.join(file);
            if std::env::var_os("UPDATE_FIXTURES").is_some() {
                std::fs::write(&path, &json).unwrap();
            }
            let on_disk = std::fs::read_to_string(&path).unwrap_or_default();
            assert_eq!(on_disk.replace("\r\n", "\n"), json, "{file} is stale");
        }
    }

    /// Manual acceptance: `INDIE_GOLDEN_RUN=<run dir> cargo test -p indie-app golden -- --ignored`.
    #[test]
    #[ignore = "needs a real flow run directory"]
    fn golden_run_is_ready_on_sky130() {
        let dir = std::env::var("INDIE_GOLDEN_RUN").expect("set INDIE_GOLDEN_RUN");
        let r = report(None, Some(Path::new(&dir)), Some("sky130")).unwrap();
        assert!(r.ready, "{:?}", r.blockers);
    }
}
