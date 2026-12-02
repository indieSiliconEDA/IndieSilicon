//! `indie equiv`: EQY equivalence checking, gold = RTL, gate = the synthesized netlist.
//!
//! Gate selection (`[equiv] gate`): `"latest-synth"` uses `runs/synth/<latest>/netlist.v`.
//! When there is no usable synth run, or the RTL / `indie.toml` changed after the latest
//! netlist was written, `indie equiv` runs `indie synth` first (decision recorded in
//! docs/status/4B-equiv.md). A project-relative path uses that netlist as given and never
//! synthesizes.
//!
//! EQY runs with the project root as its working directory and project-relative,
//! '/'-separated paths in the generated `.eqy` file (same convention as `synth.rs`), so the
//! run directory is relocatable and works unchanged on every backend.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use indie_exec::{Arg, CancelToken};
use indie_project::{EquivSection, LATEST_SYNTH};
use indie_tools::eqy::{self, EqyConfig, EqyVerdict, PartitionStatus};
use indie_tools::{Diagnostic, Severity};

use crate::Workspace;
use crate::run::{EventSink, RunCtx, RunRecord};

impl Workspace {
    /// Checks the RTL against the synthesized netlist with EQY.
    pub fn equiv(&self, cancel: CancelToken, sink: EventSink<'_>) -> Result<RunRecord> {
        run(self, cancel, sink)
    }
}

pub fn run(ws: &Workspace, cancel: CancelToken, sink: EventSink<'_>) -> Result<RunRecord> {
    let cfg: EquivSection = ws.project.manifest.equiv.clone().unwrap_or_default();
    let root = ws.project.root();
    let files = ws.rtl_files()?;
    // Resolve tools before creating a run directory, so a missing tool leaves nothing behind.
    let eqy_tool = ws.toolchain.resolve("eqy")?;
    if eqy_tool.backend.kind() == indie_exec::BackendKind::Native && cfg!(windows) {
        check_windows_prerequisites()?;
    }

    let gate = resolve_gate(ws, &cfg, &files, &cancel, sink)?;

    let mut ctx = RunCtx::create(&ws.project.runs_dir(), "equiv", cancel, sink)?;
    let dir = ctx.dir.clone();
    let rel = |p: &Path| relative(root, p);

    let sources: Vec<String> = files.iter().map(|f| rel(f)).collect();
    let includes: Vec<String> = ws.project.include_dirs().iter().map(|d| rel(d)).collect();
    let manifest = &ws.project.manifest;
    let eqy_text = eqy::eqy_file(&EqyConfig {
        top: &manifest.project.top,
        sources: &sources,
        include_dirs: &includes,
        defines: &manifest.sources.defines,
        use_slang: manifest.synth.slang,
        gate: &rel(&gate),
        strategy: cfg.strategy.as_str(),
        depth: cfg.depth,
    });
    let eqy_path = dir.join("equiv.eqy");
    std::fs::write(&eqy_path, &eqy_text)?;
    ctx.artifacts.push(eqy_path.clone());

    let work = dir.join("work");
    let args: Vec<Arg> = vec![
        "-d".into(),
        Arg::Path(work.clone()),
        "-f".into(),
        Arg::Path(eqy_path),
    ];
    let timeout = Duration::from_secs(cfg.timeout_s);
    let out = ctx.exec(&eqy_tool, &args, root, timeout)?;
    let text = format!("{}{}", out.stdout, out.stderr);
    let result = eqy::parse_log(&text);
    let traces = counterexample_traces(&work, &result);
    ctx.diagnostics = diagnostics(&result, &traces, &ws.project);
    ctx.artifacts.extend(traces.iter().map(|(_, p)| p.clone()));
    let log = work.join("logfile.txt");
    if log.is_file() {
        ctx.artifacts.push(log);
    }

    let verdict = result.verdict;
    let proven = count(&result, PartitionStatus::Proven);
    let total = result.partitions.len();
    let summary = match (verdict, out.cancelled, out.timed_out) {
        (_, true, _) => "cancelled".to_string(),
        (_, _, true) => format!("timed out after {}s", cfg.timeout_s),
        (Some(EqyVerdict::Pass), ..) => {
            format!(
                "EQUIVALENT ({proven}/{total} partitions proven, strategy {})",
                cfg.strategy.as_str()
            )
        }
        (Some(EqyVerdict::Fail), ..) => {
            let names: Vec<&str> = result
                .partitions
                .iter()
                .filter(|p| p.status == PartitionStatus::Failed)
                .map(|p| p.name.as_str())
                .collect();
            format!(
                "NOT EQUIVALENT ({}/{total} partitions differ: {})",
                names.len(),
                names.join(", ")
            )
        }
        (Some(EqyVerdict::Unknown), ..) => {
            format!("not proven ({proven}/{total} partitions proven; raise [equiv] depth)")
        }
        (Some(EqyVerdict::Timeout), ..) => "solver timeout, equivalence not proven".to_string(),
        (Some(EqyVerdict::Error), ..) | (None, ..) => format!(
            "eqy failed ({} error(s))",
            ctx.diagnostics
                .iter()
                .filter(|d| d.severity == Severity::Error)
                .count()
                .max(1)
        ),
    };
    ctx.metrics.insert("gate".into(), rel(&gate).into());
    ctx.metrics
        .insert("strategy".into(), cfg.strategy.as_str().into());
    ctx.metrics
        .insert("verdict".into(), serde_json::to_value(verdict)?);
    ctx.metrics.insert(
        "partitions".into(),
        serde_json::to_value(&result.partitions)?,
    );
    let ok = verdict == Some(EqyVerdict::Pass) && !out.cancelled && !out.timed_out;
    ctx.finish(ok, summary)
}

fn count(r: &eqy::EqyResult, status: PartitionStatus) -> usize {
    r.partitions.iter().filter(|p| p.status == status).count()
}

/// Counterexample waveforms EQY/SBY left for failing partitions: (partition, file).
fn counterexample_traces(work: &Path, r: &eqy::EqyResult) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for part in r
        .partitions
        .iter()
        .filter(|p| p.status == PartitionStatus::Failed)
    {
        let dir = work.join("strategies").join(&part.name);
        for e in walkdir::WalkDir::new(&dir).into_iter().flatten() {
            let path = e.path();
            let ext = path.extension().and_then(|e| e.to_str());
            if e.file_type().is_file() && matches!(ext, Some("vcd" | "yw" | "fst")) {
                out.push((part.name.clone(), path.to_path_buf()));
            }
        }
    }
    out.sort();
    out
}

fn diagnostics(
    r: &eqy::EqyResult,
    traces: &[(String, PathBuf)],
    project: &indie_project::Project,
) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for p in &r.partitions {
        let strat = p.strategy.as_deref().unwrap_or("?");
        let d = match p.status {
            PartitionStatus::Proven => continue,
            PartitionStatus::Failed => {
                let trace = traces
                    .iter()
                    .find(|(n, _)| *n == p.name)
                    .map(|(_, t)| format!(" (counterexample: {})", project.display_path(t)))
                    .unwrap_or_default();
                Diagnostic::new(
                    Severity::Error,
                    "eqy",
                    format!(
                        "partition '{}' is not equivalent between RTL and netlist{trace}",
                        p.name
                    ),
                )
            }
            PartitionStatus::Unknown => Diagnostic::new(
                Severity::Warning,
                "eqy",
                format!(
                    "partition '{}' could not be proven equivalent with strategy '{strat}' (unknown; try a larger [equiv] depth)",
                    p.name
                ),
            ),
            PartitionStatus::Timeout => Diagnostic::new(
                Severity::Warning,
                "eqy",
                format!("partition '{}' timed out with strategy '{strat}'", p.name),
            ),
            PartitionStatus::Error => Diagnostic::new(
                Severity::Error,
                "eqy",
                format!("strategy '{strat}' errored on partition '{}'", p.name),
            ),
        };
        out.push(d.with_code(Some(p.name.clone())));
    }
    out.extend(
        r.errors
            .iter()
            .map(|e| Diagnostic::new(Severity::Error, "eqy", e)),
    );
    out.extend(
        r.warnings
            .iter()
            // The per-partition errors above already say this.
            .filter(|w| !w.starts_with("Failed to prove equivalence for"))
            .map(|w| Diagnostic::new(Severity::Warning, "eqy", w)),
    );
    out
}

/// EQY schedules its partition proofs with `make` and runs each strategy through `bash`
/// (using `grep` and `awk`). The Windows OSS CAD Suite ships none of them, so without
/// them EQY dies with "'make' is not recognized". Fail early with the fix instead.
fn check_windows_prerequisites() -> Result<()> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
    let missing: Vec<&str> = ["make", "bash", "grep", "awk"]
        .into_iter()
        .filter(|tool| {
            !dirs.iter().any(|d| {
                ["exe", "bat", "cmd"]
                    .iter()
                    .any(|ext| d.join(format!("{tool}.{ext}")).is_file())
            })
        })
        .collect();
    anyhow::ensure!(
        missing.is_empty(),
        "eqy needs {} on PATH, but the Windows OSS CAD Suite does not include them. \
         Install MSYS2 or Git for Windows (bash, grep, awk) plus GNU make named `make`, \
         or run eqy through the Docker or WSL backend.",
        missing.join(", ")
    );
    Ok(())
}

/// The netlist to check, running synthesis first when `latest-synth` has nothing fresh.
fn resolve_gate(
    ws: &Workspace,
    cfg: &EquivSection,
    rtl: &[PathBuf],
    cancel: &CancelToken,
    sink: EventSink<'_>,
) -> Result<PathBuf> {
    let root = ws.project.root();
    if cfg.gate != LATEST_SYNTH {
        let p = root.join(&cfg.gate);
        anyhow::ensure!(
            p.is_file(),
            "[equiv] gate = {:?}: no such netlist file ({})",
            cfg.gate,
            p.display()
        );
        return Ok(p);
    }
    if let Some(net) = latest_synth_netlist(&ws.project.runs_dir())
        && !is_stale(&net, rtl, &ws.project.root().join("indie.toml"))
    {
        return Ok(net);
    }
    let rec = ws
        .synth(cancel.clone(), sink)
        .context("running synthesis before equivalence checking")?;
    anyhow::ensure!(
        rec.ok,
        "synthesis failed ({}), so there is no netlist to check; see {}",
        rec.summary,
        rec.run_dir.join("log.txt").display()
    );
    latest_synth_netlist(&ws.project.runs_dir())
        .context("synthesis succeeded but wrote no netlist.v")
}

/// `runs/synth/<latest>/netlist.v`, when the latest synth run produced one.
pub fn latest_synth_netlist(runs_dir: &Path) -> Option<PathBuf> {
    let base = runs_dir.join("synth");
    let name = std::fs::read_to_string(base.join("latest")).ok()?;
    let net = base.join(name.trim()).join("netlist.v");
    net.is_file().then_some(net)
}

/// A netlist older than any RTL source (or the manifest) no longer describes the design.
fn is_stale(netlist: &Path, rtl: &[PathBuf], manifest: &Path) -> bool {
    let Some(built) = mtime(netlist) else {
        return true;
    };
    rtl.iter()
        .map(PathBuf::as_path)
        .chain(std::iter::once(manifest))
        .filter_map(mtime)
        .any(|m| m > built)
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).ok()?.modified().ok()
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
    use indie_exec::NativeBackend;
    use indie_project::{Project, templates};
    use std::sync::Arc;

    fn project(dir: &Path, equiv_toml: &str) -> Project {
        templates::create(dir, "demo", "counter").unwrap();
        if !equiv_toml.is_empty() {
            let toml = dir.join("indie.toml");
            let text = std::fs::read_to_string(&toml).unwrap();
            std::fs::write(
                &toml,
                format!(
                    "{text}
{equiv_toml}
"
                ),
            )
            .unwrap();
        }
        Project::load(dir).unwrap()
    }

    fn empty_toolchain() -> indie_exec::Toolchain {
        indie_exec::Toolchain::new(
            Arc::new(NativeBackend::with_search_dirs(vec![])),
            None,
            Default::default(),
        )
    }

    #[test]
    fn missing_eqy_is_a_clear_error_and_leaves_no_run_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = Workspace::with_toolchain(project(&tmp.path().join("p"), ""), empty_toolchain());
        let err = ws
            .equiv(CancelToken::new(), &|_| {})
            .unwrap_err()
            .to_string();
        assert!(err.contains("eqy not found"), "{err}");
        assert!(!ws.project.runs_dir().exists());
    }

    #[test]
    fn latest_synth_netlist_follows_the_latest_pointer() {
        let tmp = tempfile::tempdir().unwrap();
        let runs = tmp.path();
        assert_eq!(latest_synth_netlist(runs), None);
        let d = runs.join("synth/20260101-000000");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(runs.join("synth/latest"), "20260101-000000").unwrap();
        assert_eq!(latest_synth_netlist(runs), None, "failed synth: no netlist");
        std::fs::write(d.join("netlist.v"), "module m; endmodule").unwrap();
        assert_eq!(latest_synth_netlist(runs), Some(d.join("netlist.v")));
    }

    #[test]
    fn netlist_older_than_rtl_is_stale() {
        let tmp = tempfile::tempdir().unwrap();
        let net = tmp.path().join("netlist.v");
        let rtl = tmp.path().join("a.v");
        let manifest = tmp.path().join("indie.toml");
        std::fs::write(&net, "n").unwrap();
        std::fs::write(&manifest, "m").unwrap();
        std::fs::write(&rtl, "r").unwrap();
        let old = SystemTime::now() - Duration::from_secs(3600);
        let f = std::fs::File::options().write(true).open(&net).unwrap();
        f.set_modified(old).unwrap();
        assert!(is_stale(&net, std::slice::from_ref(&rtl), &manifest));
        let f = std::fs::File::options().write(true).open(&net).unwrap();
        f.set_modified(SystemTime::now() + Duration::from_secs(3600))
            .unwrap();
        assert!(!is_stale(&net, &[rtl], &manifest));
    }

    #[test]
    fn explicit_gate_must_exist() {
        let tmp = tempfile::tempdir().unwrap();
        let p = project(
            &tmp.path().join("p"),
            "[equiv]
gate = \"build/nope.v\"",
        );
        let ws = Workspace::with_toolchain(p, empty_toolchain());
        let cfg = ws.project.manifest.equiv.clone().unwrap();
        let rtl = ws.rtl_files().unwrap();
        let err = resolve_gate(&ws, &cfg, &rtl, &CancelToken::new(), &|_| {})
            .unwrap_err()
            .to_string();
        assert!(err.contains("no such netlist file"), "{err}");
    }

    /// Real tools: counter synth -> equiv PASS; invert one gate -> FAIL with a trace.
    /// Needs yosys, sby, eqy and solvers (OSS CAD Suite via INDIE_OSS_CAD_SUITE). On Windows
    /// the PATH must also provide `make`, `bash`, `grep` and `awk` (see status note).
    #[test]
    #[ignore = "needs eqy + yosys + sby (OSS CAD Suite); on Windows also make/bash/grep/awk on PATH"]
    fn counter_equivalent_then_mutated_netlist_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        let ws = Workspace::with_toolchain(
            project(&dir, ""),
            indie_exec::Toolchain::detect(Default::default()),
        );

        // No synth run yet: equiv runs synthesis first.
        let r = ws.equiv(CancelToken::new(), &|_| {}).unwrap();
        assert!(r.ok, "{r:#?}");
        assert_eq!(r.metrics["verdict"], "pass");
        assert!(r.run_dir.join("equiv.eqy").is_file());
        assert!(
            ws.latest_run("synth").is_some(),
            "synth should have run first"
        );

        // Hand-edit a copy of the netlist: invert one gate.
        let net = latest_synth_netlist(&ws.project.runs_dir()).unwrap();
        let text = std::fs::read_to_string(&net).unwrap();
        let bad = text.replace(
            "assign _01_ = count[2] & _00_;",
            "assign _01_ = ~(count[2] & _00_);",
        );
        assert_ne!(
            bad, text,
            "expected gate not found in netlist:
{text}"
        );
        std::fs::write(dir.join("bad.v"), bad).unwrap();
        let toml = dir.join("indie.toml");
        let manifest = std::fs::read_to_string(&toml).unwrap();
        std::fs::write(
            &toml,
            format!(
                "{manifest}
[equiv]
gate = \"bad.v\"
"
            ),
        )
        .unwrap();
        let ws = Workspace::with_toolchain(
            Project::load(&dir).unwrap(),
            indie_exec::Toolchain::detect(Default::default()),
        );
        let r = ws.equiv(CancelToken::new(), &|_| {}).unwrap();
        assert!(!r.ok, "{r:#?}");
        assert_eq!(r.metrics["verdict"], "fail");
        assert!(r.summary.contains("NOT EQUIVALENT"), "{}", r.summary);
        assert!(r.errors() >= 1);
        assert!(
            r.artifacts
                .iter()
                .any(|a| a.extension().is_some_and(|e| e == "vcd")),
            "counterexample trace missing: {:#?}",
            r.artifacts
        );
    }
}
