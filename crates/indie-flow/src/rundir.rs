//! Run directories for flows: `runs/flow/<timestamp>/{log.txt,run.json}` plus `runs/flow/latest`,
//! the same layout `indie_core::run::RunCtx` writes for every other operation (ADR-007). This
//! crate cannot use `RunCtx` (it would make `indie-core` and `indie-flow` depend on each other),
//! so the few lines are repeated here and a test pins the naming.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::Local;

use crate::result::FlowResult;

/// The operation name, the directory below `runs/`.
pub const OP: &str = "flow";

/// Creates `<runs_root>/flow/<timestamp>/` with an empty `log.txt`. `runs_root` is
/// `Project::runs_dir()`.
pub fn create(runs_root: &Path) -> Result<PathBuf> {
    let base = runs_root.join(OP);
    std::fs::create_dir_all(&base)?;
    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    for n in 1.. {
        let name = if n == 1 {
            stamp.clone()
        } else {
            format!("{stamp}-{n}")
        };
        let dir = base.join(name);
        match std::fs::create_dir(&dir) {
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            result => result.with_context(|| format!("creating {}", dir.display()))?,
        }
        std::fs::File::create(dir.join("log.txt")).context("creating log.txt")?;
        return Ok(dir);
    }
    unreachable!()
}

/// Writes `run.json` into the result's run directory and updates `runs/flow/latest`. A run with
/// no steps (for example a `--from` that failed before any step started) is recorded but never
/// becomes `latest`, so `indie signoff` and `--from` keep pointing at a run with results.
pub fn write_record(result: &FlowResult) -> Result<()> {
    let json = serde_json::to_string_pretty(&result.to_run_json())?;
    std::fs::write(result.run_dir.join("run.json"), json).context("writing run.json")?;
    if let (Some(parent), Some(name), false) = (
        result.run_dir.parent(),
        result.run_dir.file_name(),
        result.steps.is_empty(),
    ) {
        let _ = std::fs::write(parent.join("latest"), name.to_string_lossy().as_bytes());
    }
    Ok(())
}

/// True when `run.json` says the run recorded no steps. A directory without a readable
/// `run.json` (a raw LibreLane run, for example) is not judged.
pub fn recorded_no_steps(run_dir: &Path) -> bool {
    std::fs::read_to_string(run_dir.join("run.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["flow"]["steps"].as_array().map(Vec::is_empty))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakeFlow, sample_request};
    use crate::result::ResultBuilder;
    use crate::{CancelToken, Flow};

    #[test]
    fn creates_unique_timestamped_dirs_and_records_latest() {
        let root = tempfile::tempdir().unwrap();
        let a = create(root.path()).unwrap();
        let b = create(root.path()).unwrap();
        assert_ne!(a, b);
        assert_eq!(a.parent().unwrap(), root.path().join("flow"));
        assert!(a.join("log.txt").is_file());
        let stamp = a.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(stamp.len(), "20261127-101500".len(), "{stamp}");

        let result = FakeFlow::sample()
            .run(sample_request(b.clone()), &|_| {}, &CancelToken::new())
            .unwrap();
        assert!(!result.steps.is_empty());
        write_record(&result).unwrap();
        let latest = std::fs::read_to_string(root.path().join("flow").join("latest")).unwrap();
        assert_eq!(latest, b.file_name().unwrap().to_string_lossy());
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(b.join("run.json")).unwrap()).unwrap();
        assert_eq!(v["op"], "flow");
    }

    #[test]
    fn a_run_without_steps_never_becomes_latest() {
        let root = tempfile::tempdir().unwrap();
        let good = create(root.path()).unwrap();
        let empty = create(root.path()).unwrap();
        let ok = FakeFlow::sample()
            .run(sample_request(good.clone()), &|_| {}, &CancelToken::new())
            .unwrap();
        write_record(&ok).unwrap();
        write_record(&ResultBuilder::new("fake", "sky130A", empty.clone()).build()).unwrap();
        assert!(empty.join("run.json").is_file());
        assert!(recorded_no_steps(&empty));
        assert!(!recorded_no_steps(&good));
        let latest = std::fs::read_to_string(root.path().join("flow").join("latest")).unwrap();
        assert_eq!(latest, good.file_name().unwrap().to_string_lossy());
    }
}
