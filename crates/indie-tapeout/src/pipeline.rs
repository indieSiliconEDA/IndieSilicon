//! `indie tapeout <shuttle>`: wrap, flow, signoff gate, precheck, full gate, package.
//!
//! `package_only` skips the wrap and the flow, and nothing else: the PDK check, the signoff
//! gate, the precheck and the full gate all run on the existing run. There is no switch that
//! skips them (see [`crate::gate`]).

use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use indie_pdk::Pdk;
use indie_project::Project;
use indie_signoff::collect::collect;
use indie_signoff::report::{ReportInput, RunMeta, render_html};
use indie_signoff::{Check, CheckKind, CheckStatus, Readiness};
use serde::Serialize;

use crate::gate::{admit, require_full, require_signoff};
use crate::package::{Manifest, build};
use crate::shuttle::{Ctx, Entry, Env, FlowPlan, Shuttle, Source, fact_line};

#[derive(Debug, Clone)]
pub struct Options {
    /// Skip the wrap and the flow; use the existing run.
    pub package_only: bool,
    /// With `package_only`: the run to package (default: the shuttle's own run location).
    pub run_dir: Option<PathBuf>,
    pub out_dir: PathBuf,
    /// wafer.space slot.
    pub slot: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub shuttle: String,
    pub pdk: String,
    pub run_dir: PathBuf,
    /// What ran, in order.
    pub steps: Vec<String>,
    /// The signoff-only verdict (before the precheck).
    pub signoff: Readiness,
    pub precheck: Check,
    /// The final verdict: signoff plus the precheck.
    pub ready: Readiness,
    pub package: PathBuf,
    pub manifest: Manifest,
}

fn safe_relative(p: &Path) -> bool {
    p.is_relative() && p.components().all(|c| matches!(c, Component::Normal(_)))
}

pub fn tapeout(
    shuttle: &dyn Shuttle,
    project: &Project,
    pdk: &Pdk,
    opts: &Options,
    env: &dyn Env,
    progress: &dyn Fn(&str),
) -> Result<Outcome> {
    admit(shuttle, pdk)?;
    let ctx = Ctx {
        project_root: project.root().to_path_buf(),
        top: project.manifest.project.top.clone(),
        pdk: pdk.name.clone(),
        slot: opts.slot.clone(),
    };
    let mut steps = Vec::new();

    let run_dir = if opts.package_only {
        steps.push("flow skipped (--package-only)".to_string());
        match &opts.run_dir {
            Some(d) => d.clone(),
            None => shuttle.run_dir(&ctx)?,
        }
    } else {
        progress("wrapping the project for the shuttle");
        match shuttle.wrap(&ctx, env)? {
            FlowPlan::IndieFlow => {
                steps.push("indie flow".into());
                progress("running the flow");
                env.run_indie_flow()?
            }
            FlowPlan::Harness {
                files,
                steps: harness,
            } => {
                for (rel, text) in files {
                    if !safe_relative(&rel) {
                        bail!(
                            "the shuttle wants to write {}, outside the project",
                            rel.display()
                        );
                    }
                    let path = ctx.project_root.join(&rel);
                    if let Some(parent) = path.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::write(&path, text).with_context(|| path.display().to_string())?;
                }
                for step in harness {
                    progress(&step.label);
                    let out = env.run(&step)?;
                    if !out.ok() {
                        bail!("{} failed (exit {:?}): {}", step.label, out.code, out.tail);
                    }
                    steps.push(step.label);
                }
                shuttle.run_dir(&ctx)?
            }
        }
    };
    if !run_dir.is_dir() {
        bail!("the run directory {} does not exist", run_dir.display());
    }

    progress("checking signoff");
    let mut result = collect(&run_dir);
    let signoff = require_signoff(&result, pdk)?;

    progress("running the shuttle precheck");
    let precheck = shuttle.precheck(&ctx, &run_dir, env);
    steps.push("shuttle precheck".into());
    // collect() leaves a NotRun placeholder; the real result replaces it.
    result.checks.retain(|c| c.kind != CheckKind::Precheck);
    result.checks.push(precheck.clone());
    let ready = require_full(&result, pdk)?;

    progress("writing the package");
    let meta = RunMeta::from_run_dir(&run_dir);
    let html = render_html(&ReportInput {
        design: &ctx.top,
        pdk: &pdk.name,
        pdk_class: pdk.class,
        result: &result,
        meta: &meta,
    });
    let checklist = shuttle.checklist();
    let bytes = |name: &str, b: Vec<u8>| Entry {
        zip_path: name.into(),
        source: Source::Bytes(b),
        required: true,
    };
    let mut entries = shuttle.entries(&ctx, &run_dir);
    entries.extend([
        bytes("signoff.html", html.into_bytes()),
        bytes(
            "signoff.json",
            serde_json::to_vec_pretty(&serde_json::json!({
                "pdk": pdk.name,
                "pdk_class": pdk.class.to_string(),
                "ready": ready,
                "checks": result.checks,
            }))?,
        ),
        bytes("precheck.json", serde_json::to_vec_pretty(&precheck)?),
        bytes(
            "README.md",
            readme(shuttle, &ctx, pdk, &precheck).into_bytes(),
        ),
        bytes("CHECKLIST.md", checklist.to_markdown().into_bytes()),
    ]);
    let package = opts
        .out_dir
        .join(format!("{}-{}.zip", ctx.top, shuttle.id()));
    let manifest = build(&package, &entries, shuttle.id(), &pdk.name, &ctx.top)?;
    Ok(Outcome {
        shuttle: shuttle.id().into(),
        pdk: pdk.name.clone(),
        run_dir,
        steps,
        signoff,
        precheck,
        ready,
        package,
        manifest,
    })
}

fn readme(shuttle: &dyn Shuttle, ctx: &Ctx, pdk: &Pdk, precheck: &Check) -> String {
    let c = shuttle.checklist();
    let unconfirmed: Vec<String> = c
        .facts
        .iter()
        .chain(std::iter::once(&c.licence))
        .filter(|f| !f.confirmed)
        .map(|f| format!("- {}", fact_line(f)))
        .collect();
    let status = match precheck.status {
        CheckStatus::Pass => "passed",
        CheckStatus::Fail => "FAILED",
        CheckStatus::NotRun => "did not run",
    };
    format!(
        "# {top}: package for {title}\n\n\
         PDK: {pdk} ({class}). Built by indie-tapeout. **Nothing has been submitted.** You upload this yourself.\n\n\
         - Signoff: every required check passed (see signoff.html and signoff.json).\n\
         - Shuttle precheck ({tool}): {status}. {summary}\n\
         - A local precheck is not acceptance by the shuttle: their own checks and review decide.\n\n\
         manifest.json lists every file with its sha256. CHECKLIST.md lists what is left to do.\n\n\
         ## Facts to verify against the current docs\n\n{unconfirmed}\n",
        top = ctx.top,
        title = shuttle.title(),
        pdk = pdk.name,
        class = pdk.class,
        tool = shuttle.id(),
        summary = precheck.summary,
        unconfirmed = unconfirmed.join("\n"),
    )
}

/// `<project>/runs/tapeout/<timestamp>`, the default place for a package.
pub fn default_out_dir(project: &Project) -> PathBuf {
    project
        .runs_dir()
        .join("tapeout")
        .join(chrono::Local::now().format("%Y%m%d-%H%M%S").to_string())
}
