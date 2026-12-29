//! The real step runner: each step calls the existing core operation. Nothing here reimplements
//! a tool (hard rule 1).

use std::path::Path;

use anyhow::{Context, Result, anyhow};
use indie_flow::rundir;
use indie_pdk::Catalog;
use indie_signoff::report::{ReportInput, Require, RunMeta, gate, render_html};
use indie_signoff::{CheckStatus, collect::collect, manufacturing_ready};
use regex::Regex;
use serde_json::Map;

use super::{SignoffInfo, Step, StepContext, StepOutcome, StepRunner};
use crate::flowrun::{FlowFactory, StepRange, default_factory, run_prepared, with_deadline};
use crate::run::RunRecord;
use crate::{Event, Workspace};

const LOG_TAIL_LINES: usize = 30;
const DEFAULT_FLOW_TIMEOUT_S: u64 = 3600;

/// Runs the pipeline steps through `indie-core` operations.
pub struct CoreSteps {
    flow: FlowFactory,
}

impl CoreSteps {
    pub fn new() -> Self {
        Self {
            flow: default_factory(),
        }
    }

    /// For tests: how the flow is set up (a scripted flow instead of Docker).
    pub fn with_flow_factory(flow: FlowFactory) -> Self {
        Self { flow }
    }
}

impl Default for CoreSteps {
    fn default() -> Self {
        Self::new()
    }
}

fn no_events(_: &Event) {}

fn from_record(r: RunRecord) -> StepOutcome {
    let log_tail = std::fs::read_to_string(r.run_dir.join("log.txt"))
        .map(|t| tail(&t, LOG_TAIL_LINES))
        .unwrap_or_default();
    StepOutcome {
        ok: r.ok,
        summary: r.summary,
        diagnostics: r.diagnostics,
        log_tail,
        run_dir: Some(r.run_dir),
        ..Default::default()
    }
}

fn tail(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

impl StepRunner for CoreSteps {
    fn run(&self, step: Step, ws: &Workspace, cx: &StepContext<'_>) -> Result<StepOutcome> {
        let cancel = cx.cancel.clone();
        match step {
            Step::Lint => Ok(from_record(ws.lint(cancel, &no_events)?)),
            Step::Sim => Ok(from_record(ws.sim(cancel, &no_events)?)),
            Step::Formal => {
                if cx.optional && ws.toolchain.resolve("sby").is_err() {
                    return Ok(skipped(
                        "the RTL has assertions but SymbiYosys (sby) is not installed",
                    ));
                }
                Ok(from_record(ws.formal(cancel, &no_events)?))
            }
            Step::Synth => Ok(from_record(ws.synth(cancel, &no_events)?)),
            Step::Flow => self.flow(ws, cx),
            Step::Signoff => signoff(
                ws,
                cx.report_dir,
                cx.flow_run
                    .context("Autopilot has no successful flow run")?,
            ),
        }
    }
}

fn skipped(why: &str) -> StepOutcome {
    StepOutcome {
        ok: true,
        skipped: true,
        summary: why.to_string(),
        ..Default::default()
    }
}

impl CoreSteps {
    fn flow(&self, ws: &Workspace, cx: &StepContext<'_>) -> Result<StepOutcome> {
        let secs = ws
            .project
            .manifest
            .agent
            .as_ref()
            .and_then(|a| a.flow_timeout_s)
            .map_or(DEFAULT_FLOW_TIMEOUT_S, |s| u64::from(s.max(1)));
        let (res, timed_out) = with_deadline(cx.cancel, secs, |token| {
            let setup = (self.flow)(&ws.project, &Map::new(), token)?;
            run_prepared(&ws.project, setup, &StepRange::default(), &|_| {}, token)
        });
        let r = res?;
        let mut summary = r.summary.clone();
        if timed_out {
            summary = format!("stopped after the flow time limit ({secs} s): {summary}");
        }
        let log_tail = std::fs::read_to_string(r.run_dir.join("log.txt"))
            .map(|t| tail(&t, LOG_TAIL_LINES))
            .unwrap_or_default();
        Ok(StepOutcome {
            ok: r.ok && !r.cancelled,
            summary,
            diagnostics: r.diagnostics.clone(),
            log_tail,
            run_dir: Some(r.run_dir),
            ..Default::default()
        })
    }
}

/// Reads the reports of this invocation's flow run and writes an HTML report.
/// The verdict `ok` means every required check passed; `ready` also needs a manufacturable PDK.
fn signoff(ws: &Workspace, report_dir: &Path, run_dir: &Path) -> Result<StepOutcome> {
    let project = &ws.project;
    if rundir::recorded_no_steps(run_dir) {
        return Err(anyhow!(
            "{} recorded no flow steps, so there is nothing to check",
            run_dir.display()
        ));
    }
    let pdk_name = &project
        .manifest
        .pdk
        .as_ref()
        .ok_or_else(|| anyhow!("indie.toml has no [pdk] section"))?
        .name;
    let catalog = Catalog::embedded();
    let pdk = catalog.find(pdk_name)?;
    let result = collect(run_dir);
    let clean = gate(&result, pdk.class, Require::Clean);
    let verdict = manufacturing_ready(&result, pdk.class);

    let meta = RunMeta::from_run_dir(run_dir);
    let html = render_html(&ReportInput {
        design: &project.manifest.project.top,
        pdk: &pdk.name,
        pdk_class: pdk.class,
        result: &result,
        meta: &meta,
    });
    let path = report_dir.join("signoff.html");
    std::fs::write(&path, html).with_context(|| format!("writing {}", path.display()))?;

    // One line per check that did not pass, then the counts. Blockers are left out on purpose:
    // they talk about what the PDK may be used for, and this summary only reports the checks.
    let total = result.checks.len();
    let passed = result
        .checks
        .iter()
        .filter(|c| c.status == CheckStatus::Pass)
        .count();
    let mut summary = format!("{passed} of {total} signoff checks pass");
    for c in result
        .checks
        .iter()
        .filter(|c| c.status != CheckStatus::Pass)
    {
        let status = if c.status == CheckStatus::Fail {
            "FAIL"
        } else {
            "not run"
        };
        summary.push_str(&format!("; {status} {}: {}", c.kind.label(), c.summary));
    }
    Ok(StepOutcome {
        ok: clean.pass,
        summary,
        run_dir: Some(run_dir.to_path_buf()),
        reports: vec![path],
        signoff: Some(SignoffInfo {
            ready: verdict.ready,
        }),
        ..Default::default()
    })
}

/// True when the RTL files contain `assert`, `assume` or `cover` statements (`assert property
/// (...)`, `assert (...)`). Line comments are ignored.
// shortcut: block comments and strings are not stripped, so a commented-out assertion in /* */
// turns formal on; upgrade when a real parser is available.
pub fn has_assertions(ws: &Workspace) -> bool {
    let re = Regex::new(r"\b(assert|assume|cover)\s*(property\b|\()").expect("valid regex");
    let Ok(files) = ws.rtl_files() else {
        return false;
    };
    files.iter().any(|f| {
        std::fs::read_to_string(f).is_ok_and(|t| {
            t.lines()
                .any(|l| re.is_match(l.split("//").next().unwrap_or("")))
        })
    })
}
