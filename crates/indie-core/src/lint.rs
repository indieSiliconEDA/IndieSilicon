//! `indie lint`: Verilator `--lint-only` (preferred) or Icarus `-t null`.

use std::time::Duration;

use anyhow::Result;
use indie_exec::{Arg, CancelToken, ExecError};
use indie_project::LintTool;
use indie_tools::{iverilog, verilator};

use crate::run::{EventSink, RunCtx, RunRecord};
use crate::{Workspace, define_and_include_args};

const LINT_TIMEOUT: Duration = Duration::from_secs(300);

pub fn run(ws: &Workspace, cancel: CancelToken, sink: EventSink<'_>) -> Result<RunRecord> {
    let files = ws.rtl_files()?;
    let manifest = &ws.project.manifest;
    let top = &manifest.project.top;

    let use_verilator = match manifest.lint.tool {
        LintTool::Verilator => true,
        LintTool::Icarus => false,
        LintTool::Auto => ws.toolchain.resolve("verilator").is_ok(),
    };

    let tool = if use_verilator {
        ws.toolchain.resolve("verilator")?
    } else {
        ws.toolchain.resolve("iverilog").map_err(|e| match e {
            ExecError::ToolNotFound { .. } => anyhow::anyhow!(
                "no lint tool found: install Verilator or Icarus Verilog (see `indie doctor`)"
            ),
            other => other.into(),
        })?
    };

    let mut ctx = RunCtx::create(&ws.project.runs_dir(), "lint", cancel, sink)?;
    let root = ws.project.root();

    let out = if use_verilator {
        let mut args: Vec<Arg> = vec![
            "--lint-only".into(),
            "-Wno-fatal".into(),
            "--top-module".into(),
            top.as_str().into(),
        ];
        args.extend(define_and_include_args(ws));
        args.extend(
            manifest
                .lint
                .extra_args
                .iter()
                .map(|a| Arg::from(a.as_str())),
        );
        args.extend(files.iter().map(|f| Arg::from(f.as_path())));
        let out = ctx.exec(&tool, &args, root, LINT_TIMEOUT)?;
        let text = format!("{}{}", out.stdout, out.stderr);
        ctx.diagnostics = verilator::parse(&text, &|p| tool.host_path(p));
        out
    } else {
        let mut args: Vec<Arg> = vec![
            "-g2012".into(),
            "-t".into(),
            "null".into(),
            "-s".into(),
            top.as_str().into(),
        ];
        args.extend(define_and_include_args(ws));
        args.extend(
            manifest
                .lint
                .extra_args
                .iter()
                .map(|a| Arg::from(a.as_str())),
        );
        args.extend(files.iter().map(|f| Arg::from(f.as_path())));
        let out = ctx.exec(&tool, &args, root, LINT_TIMEOUT)?;
        let text = format!("{}{}", out.stdout, out.stderr);
        ctx.diagnostics = iverilog::parse(&text, &|p| tool.host_path(p));
        out
    };

    ctx.metrics.insert("tool".into(), tool.name.clone().into());
    ctx.metrics.insert("files".into(), files.len().into());
    let ok = out.success() && !ctx.has_errors();
    let errors = ctx
        .diagnostics
        .iter()
        .filter(|d| d.severity == indie_tools::Severity::Error)
        .count();
    let warnings = ctx.diagnostics.len() - errors;
    let summary = if out.cancelled {
        "cancelled".to_string()
    } else if ok {
        format!(
            "{} clean: {} file(s), {warnings} warning(s)",
            tool.name,
            files.len()
        )
    } else {
        format!("{}: {errors} error(s), {warnings} warning(s)", tool.name)
    };
    ctx.finish(ok, summary)
}
