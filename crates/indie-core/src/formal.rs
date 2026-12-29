//! `indie formal`: SymbiYosys bounded model checking, proofs and cover.
//!
//! The `.sby` file is generated into the run directory (`runs/formal/<time>/formal.sby`).
//! Design files stay in the project: the `[files]` section points at them with paths
//! relative to the run directory, and each file keeps its project-relative path inside SBY's
//! `src/` copy, so every message names a project-relative location. `sby` runs once per
//! task (`bmc`, `prove`, `cover`) with the run directory as its working directory.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use globset::{Glob, GlobSetBuilder};
use indie_exec::{Arg, CancelToken};
use indie_project::{FormalMode, FormalSection};
use indie_tools::sby::{
    self, SbyConfig, SbyFile, SbyResult, Verdict, check_path, parse_output, parse_status_file,
    validate_engine,
};
use serde::Serialize;
use walkdir::WalkDir;

use crate::Workspace;
use crate::run::{EventSink, RunCtx, RunRecord};

/// Extra wall-clock time on top of `timeout_s` for sby's own start-up and clean-up.
const GRACE: Duration = Duration::from_secs(60);

/// Command-line overrides of `[formal]`.
#[derive(Debug, Clone, Default)]
pub struct FormalOptions {
    /// Run only these modes (instead of `[formal] mode`).
    pub modes: Option<Vec<FormalMode>>,
    pub depth: Option<u32>,
    pub engine: Option<String>,
}

impl Workspace {
    /// Runs the `[formal]` tasks of this project.
    pub fn formal(&self, cancel: CancelToken, sink: EventSink<'_>) -> Result<RunRecord> {
        run(self, &FormalOptions::default(), cancel, sink)
    }

    /// Like [`Workspace::formal`], with overrides from the command line.
    pub fn formal_with(
        &self,
        opts: &FormalOptions,
        cancel: CancelToken,
        sink: EventSink<'_>,
    ) -> Result<RunRecord> {
        run(self, opts, cancel, sink)
    }
}

/// The per-task entry in `run.json` metrics (`metrics.tasks`).
#[derive(Debug, Serialize)]
struct TaskMetrics {
    task: String,
    verdict: Option<Verdict>,
    return_code: Option<i32>,
    steps_checked: Option<u32>,
    proved_by_induction: bool,
    engine: Option<String>,
    /// Trace files relative to the run directory.
    traces: Vec<String>,
    failures: Vec<sby::Property>,
    reached: Vec<sby::Property>,
    duration_ms: u128,
}

pub fn run(
    ws: &Workspace,
    opts: &FormalOptions,
    cancel: CancelToken,
    sink: EventSink<'_>,
) -> Result<RunRecord> {
    let root = ws.project.root();
    let manifest = &ws.project.manifest;
    let section: FormalSection = manifest.formal.clone().unwrap_or_default();

    let modes = opts.modes.clone().unwrap_or_else(|| section.mode.modes());
    anyhow::ensure!(!modes.is_empty(), "[formal] mode lists no tasks");
    let depth = opts.depth.unwrap_or(section.depth);
    anyhow::ensure!(depth >= 1, "[formal] depth must be at least 1");
    let engine = opts
        .engine
        .clone()
        .unwrap_or_else(|| section.engine.clone());
    validate_engine(&engine).map_err(anyhow::Error::msg)?;
    let top = section
        .top
        .clone()
        .unwrap_or_else(|| manifest.project.top.clone());
    indie_toolhost::paths::validate_identifier("[formal] top", &top).map_err(anyhow::Error::msg)?;

    let files = formal_files(ws, &section)?;
    for f in &files {
        check_path(&relative(root, f)).map_err(anyhow::Error::msg)?;
    }
    let sby_tool = ws.toolchain.resolve("sby")?;

    let mut ctx = RunCtx::create(&ws.project.runs_dir(), "formal", cancel, sink)?;
    let dir = ctx.dir.clone();

    // Paths in the .sby are relative so the file is portable across backends. `sby` runs in
    // the run directory; each task's `src/` is two levels below it.
    let depth_below_root = dir.strip_prefix(root)?.components().count();
    let up_to_root = "../".repeat(depth_below_root);
    let sby_files: Vec<SbyFile> = files
        .iter()
        .map(|f| {
            let rel = relative(root, f);
            SbyFile {
                source: format!("{up_to_root}{rel}"),
                dest: rel,
            }
        })
        .collect();
    let include_dirs: Vec<String> = ws
        .project
        .include_dirs()
        .iter()
        .map(|d| format!("../../{up_to_root}{}", relative(root, d)))
        .collect();
    let mut defines = manifest.sources.defines.clone();
    defines.extend(section.defines.clone());

    let task_names: Vec<&str> = modes.iter().map(|m| m.as_str()).collect();
    let sby_text = sby::sby_file(&SbyConfig {
        top: &top,
        modes: &task_names,
        depth,
        engine: &engine,
        multiclock: section.multiclock,
        defines: &defines,
        include_dirs: &include_dirs,
        files: &sby_files,
        timeout_s: section.timeout_s,
    });
    std::fs::write(dir.join("formal.sby"), &sby_text).context("writing formal.sby")?;

    let timeout = Duration::from_secs(section.timeout_s) + GRACE;
    let source_line = |file: &str, line: u32| -> Option<String> {
        let text = std::fs::read_to_string(root.join(file)).ok()?;
        text.lines()
            .nth(line.checked_sub(1)? as usize)
            .map(str::to_string)
    };

    let mut tasks: Vec<TaskMetrics> = Vec::new();
    let mut summary_parts: Vec<String> = Vec::new();
    let mut cancelled = false;
    for mode in &modes {
        let task = mode.as_str();
        let args: Vec<Arg> = vec!["-f".into(), "formal.sby".into(), task.into()];
        let out = ctx.exec(&sby_tool, &args, &dir, timeout)?;
        if out.cancelled {
            cancelled = true;
            break;
        }
        let text = format!("{}{}", out.stdout, out.stderr);
        let mut result: SbyResult = parse_output(&text);
        let task_dir = dir.join(format!("formal_{task}"));
        if result.verdict.is_none()
            && let Some(v) = std::fs::read_to_string(task_dir.join("status"))
                .ok()
                .and_then(|t| parse_status_file(&t))
        {
            result.verdict = Some(v);
        }
        if out.timed_out && result.verdict.is_none() {
            result.verdict = Some(Verdict::Timeout);
            result.timed_out = true;
        }

        ctx.diagnostics.extend(sby::diagnostics(
            task,
            &result,
            &|p| {
                let host = sby_tool.host_path(p);
                if host.is_relative() {
                    root.join(host)
                } else {
                    host
                }
            },
            &source_line,
        ));
        let mut traces = Vec::new();
        for t in &result.traces {
            let p = dir.join(t);
            if p.is_file() {
                traces.push(t.clone());
                if !ctx.artifacts.contains(&p) {
                    ctx.artifacts.push(p);
                }
            }
        }
        summary_parts.push(task_summary(task, &result));
        tasks.push(TaskMetrics {
            task: task.to_string(),
            verdict: result.verdict,
            return_code: result.return_code,
            steps_checked: result.steps_checked,
            proved_by_induction: result.proved_by_induction,
            engine: result.engine.clone(),
            traces,
            failures: result.failures,
            reached: result.reached,
            duration_ms: out.duration_ms,
        });
    }

    let ok = !cancelled
        && tasks.len() == modes.len()
        && tasks.iter().all(|t| t.verdict == Some(Verdict::Pass));
    ctx.metrics.insert("top".into(), top.into());
    ctx.metrics.insert("depth".into(), depth.into());
    ctx.metrics
        .insert("tasks".into(), serde_json::to_value(&tasks)?);
    let summary = if cancelled {
        "cancelled".to_string()
    } else {
        summary_parts.join("; ")
    };
    ctx.finish(ok, summary)
}

fn task_summary(task: &str, r: &SbyResult) -> String {
    let steps = r
        .steps_checked
        .map(|s| format!(" ({s} steps)"))
        .unwrap_or_default();
    match r.verdict {
        Some(Verdict::Pass) if r.proved_by_induction => format!("{task}: proved by induction"),
        Some(Verdict::Pass) if task == "cover" => {
            format!("{task}: {} cover statement(s) reached", r.reached.len())
        }
        Some(Verdict::Pass) => format!("{task}: PASS{steps}"),
        Some(Verdict::Fail) => {
            let n = r.failures.len();
            match r.failures.first().and_then(|f| f.step) {
                Some(step) => format!("{task}: FAIL ({n} failing, first at step {step})"),
                None => format!("{task}: FAIL ({n} failing)"),
            }
        }
        Some(Verdict::Unknown) => format!("{task}: UNKNOWN"),
        Some(Verdict::Timeout) => format!("{task}: TIMEOUT"),
        Some(Verdict::Error) | None => format!("{task}: ERROR"),
    }
}

/// RTL files plus `[formal] sources`, absolute, without duplicates.
fn formal_files(ws: &Workspace, section: &FormalSection) -> Result<Vec<PathBuf>> {
    let mut files = ws.rtl_files()?;
    if !section.sources.is_empty() {
        for f in glob_in(ws.project.root(), &section.sources)? {
            if !files.contains(&f) {
                files.push(f);
            }
        }
    }
    for f in &files {
        if !f.is_file() {
            bail!("source file {} does not exist", f.display());
        }
    }
    Ok(files)
}

/// Files under `root` matching any of `patterns`, sorted (skips `runs/`, `.git/`, ...).
pub(crate) fn glob_in(root: &Path, patterns: &[String]) -> Result<Vec<PathBuf>> {
    let mut builder = GlobSetBuilder::new();
    for p in patterns {
        builder.add(
            Glob::new(p).with_context(|| format!("bad glob pattern '{p}' in [formal] sources"))?,
        );
    }
    let set = builder.build()?;
    let walker = WalkDir::new(root).into_iter().filter_entry(|e| {
        !(e.file_type().is_dir()
            && e.depth() > 0
            && ["runs", ".git", ".indie", "target", "node_modules"]
                .contains(&e.file_name().to_string_lossy().as_ref()))
    });
    let mut out = Vec::new();
    for entry in walker.flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        if let Ok(rel) = entry.path().strip_prefix(root)
            && set.is_match(rel.to_string_lossy().replace('\\', "/"))
        {
            out.push(entry.path().to_path_buf());
        }
    }
    out.sort();
    anyhow::ensure!(
        !out.is_empty(),
        "no files match [formal] sources = {patterns:?}"
    );
    Ok(out)
}

/// Project-relative, '/'-separated path (falls back to the absolute path).
fn relative(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_in_matches_and_skips_runs() {
        let tmp = tempfile::tempdir().unwrap();
        for f in [
            "props/a.sv",
            "props/sub/b.sv",
            "runs/formal/x/props/c.sv",
            "rtl/d.v",
        ] {
            let p = tmp.path().join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "").unwrap();
        }
        let got = glob_in(tmp.path(), &["props/**/*.sv".into()]).unwrap();
        let names: Vec<_> = got.iter().map(|p| relative(tmp.path(), p)).collect();
        assert_eq!(names, vec!["props/a.sv", "props/sub/b.sv"]);
        assert!(glob_in(tmp.path(), &["nothing/*.sv".into()]).is_err());
    }
}
