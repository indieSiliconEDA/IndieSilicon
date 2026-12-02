//! `indie synth`: Yosys synthesis with cell statistics. Without `[pdk]` the flow is generic
//! (technology-independent). With `[pdk]` it maps to the PDK's standard cells (`dfflibmap`,
//! `abc -liberty`) and reports area, running Yosys on the Linux backend that holds the PDK.
//!
//! Yosys runs with the project root as its working directory and project-relative,
//! '/'-separated paths in the script. That works unchanged on every backend, including
//! YoWASP's sandboxed WebAssembly build, which can only see its working directory. (The
//! Liberty files of a PDK are the exception: absolute paths on the Linux backend.)

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use indie_exec::{
    Arg, Backend, BackendKind, CancelToken, DockerBackend, DockerConfig, ResolvedTool,
};
use indie_pdk::{Corner, LinuxHost, OpenOptions, PdkManager, PdkPaths, open_host};
use indie_project::BackendChoice;
use indie_tools::yosys::{
    PdkSynth, SynthScript, locate_declarations, parse_log, parse_report, parse_stat_json,
    synth_script,
};
use indie_tools::{Diagnostic, Severity};

use crate::Workspace;
use crate::run::{EventSink, RunCtx, RunRecord};

const SYNTH_TIMEOUT: Duration = Duration::from_secs(1800);

/// An installed PDK and a Yosys on the same Linux backend.
#[derive(Debug)]
pub struct PdkTarget {
    pub paths: PdkPaths,
    pub yosys: ResolvedTool,
}

pub fn run(ws: &Workspace, cancel: CancelToken, sink: EventSink<'_>) -> Result<RunRecord> {
    let files = ws.rtl_files()?;
    // Everything is resolved before the run directory exists, so a missing PDK or tool
    // leaves no half-written run behind.
    let target = match &ws.project.manifest.pdk {
        Some(p) => Some(pdk_target(ws, &p.name, p.std_cell_lib.as_deref(), &cancel)?),
        None => None,
    };
    run_files(ws, files, target, cancel, sink)
}

/// PDK synthesis with an explicit target (tests, and callers that located the PDK already).
pub fn run_with_pdk(
    ws: &Workspace,
    target: PdkTarget,
    cancel: CancelToken,
    sink: EventSink<'_>,
) -> Result<RunRecord> {
    run_files(ws, ws.rtl_files()?, Some(target), cancel, sink)
}

fn run_files(
    ws: &Workspace,
    files: Vec<PathBuf>,
    target: Option<PdkTarget>,
    cancel: CancelToken,
    sink: EventSink<'_>,
) -> Result<RunRecord> {
    let yosys = match &target {
        Some(t) => t.yosys.clone(),
        None => ws.toolchain.resolve("yosys")?,
    };
    let root = ws.project.root();
    let manifest = &ws.project.manifest;

    let mut ctx = RunCtx::create(&ws.project.runs_dir(), "synth", cancel, sink)?;
    let dir = ctx.dir.clone();
    let rel = |p: &Path| relative(root, p);

    let sources: Vec<String> = files.iter().map(|f| rel(f)).collect();
    let includes: Vec<String> = ws.project.include_dirs().iter().map(|d| rel(d)).collect();
    let (stat, net_json, net_v) = (
        dir.join("stat.json"),
        dir.join("netlist.json"),
        dir.join("netlist.v"),
    );
    let (seq_json, stat_txt) = (dir.join("stat_seq.json"), dir.join("stat.txt"));
    let (seq_rel, txt_rel) = (rel(&seq_json), rel(&stat_txt));
    let liberty: Vec<String> = target
        .as_ref()
        .map(|t| t.paths.liberty(Corner::Typical).to_vec())
        .unwrap_or_default();
    let period = manifest.constraints.as_ref().map(|c| c.clock_period_ns);
    let script = synth_script(&SynthScript {
        top: &manifest.project.top,
        sources: &sources,
        include_dirs: &includes,
        defines: &manifest.sources.defines,
        use_slang: manifest.synth.slang,
        stat_json: &rel(&stat),
        netlist_json: &rel(&net_json),
        netlist_v: &rel(&net_v),
        pdk: target.as_ref().map(|_| PdkSynth {
            liberty: &liberty,
            clock_period_ns: period,
            seq_json: &seq_rel,
            stat_txt: &txt_rel,
        }),
    });
    let script_path = dir.join("synth.ys");
    std::fs::write(&script_path, &script)?;

    let args: Vec<Arg> = vec![
        "-q".into(),
        "-l".into(),
        rel(&dir.join("yosys.log")).into(),
        "-s".into(),
        rel(&script_path).into(),
    ];
    let out = ctx.exec(&yosys, &args, root, SYNTH_TIMEOUT)?;
    let text = format!("{}{}", out.stdout, out.stderr);
    let map = |p: &str| {
        let host = yosys.host_path(p);
        if host.is_relative() {
            root.join(host)
        } else {
            host
        }
    };
    let mut stats = std::fs::read_to_string(&stat)
        .ok()
        .and_then(|t| parse_stat_json(&t));
    if target.is_some() {
        // The full log also holds the notes `-q` hides (removed unused modules).
        let log = std::fs::read_to_string(dir.join("yosys.log")).unwrap_or(text);
        ctx.diagnostics = parse_report(&log, &map);
        locate_declarations(&mut ctx.diagnostics, &files);
        if let Some(s) = stats.take() {
            let seq = std::fs::read_to_string(&seq_json).unwrap_or_default();
            let (s, unmapped) = s.with_library(&seq);
            let unmapped: Vec<&str> = unmapped
                .iter()
                .map(String::as_str)
                .filter(|n| *n != "$scopeinfo")
                .collect();
            if !unmapped.is_empty() {
                ctx.diagnostics.push(
                    Diagnostic::new(
                        Severity::Warning,
                        "yosys",
                        format!(
                            "cells left unmapped (area not counted): {}",
                            unmapped.join(", ")
                        ),
                    )
                    .with_code(Some("UNMAPPED".into())),
                );
            }
            stats = Some(s);
        }
        if stat_txt.is_file() {
            ctx.artifacts.push(stat_txt.clone());
        }
    } else {
        ctx.diagnostics = parse_log(&text, &map);
    }

    for p in [&net_json, &net_v] {
        if p.is_file() {
            ctx.artifacts.push(p.clone());
        }
    }
    let ok = out.success() && !ctx.has_errors() && stats.is_some();
    let summary = match (&stats, out.cancelled) {
        (_, true) => "cancelled".to_string(),
        (Some(s), _) if ok && s.area_um2.is_some() => format!(
            "{} cells ({} types), {:.3} um2 on {}",
            s.cells,
            s.cells_by_type.len(),
            s.area_um2.unwrap_or_default(),
            target.as_ref().map_or("", |t| t.paths.pdk.as_str()),
        ),
        (Some(s), _) if ok => format!(
            "{} cells ({} types), {} wires",
            s.cells,
            s.cells_by_type.len(),
            s.wires
        ),
        _ => format!(
            "yosys failed ({} error(s))",
            ctx.diagnostics
                .iter()
                .filter(|d| d.severity == indie_tools::Severity::Error)
                .count()
                .max(1)
        ),
    };
    if let Some(s) = stats {
        ctx.metrics.insert("stats".into(), serde_json::to_value(s)?);
    }
    if let Some(t) = &target {
        ctx.metrics.insert(
            "pdk".into(),
            serde_json::json!({
                "name": t.paths.pdk,
                "std_cell_lib": t.paths.std_cell_lib,
                "corner": Corner::Typical.to_string(),
                "liberty": liberty,
                "clock_period_ns": period,
            }),
        );
    }
    ctx.finish(ok, summary)
}

/// The installed PDK and a Yosys on the same Linux backend. The Liberty files are Linux
/// paths, so a Windows Yosys cannot read them.
fn pdk_target(
    ws: &Workspace,
    name: &str,
    std_cell_lib: Option<&str>,
    cancel: &CancelToken,
) -> Result<PdkTarget> {
    // `[backends] yosys = "docker"` (or wsl, native) also says where the PDK lives.
    let opts = OpenOptions {
        backend: match ws.toolchain.preference("yosys") {
            BackendChoice::Auto => None,
            BackendChoice::Native => Some(BackendKind::Native),
            BackendChoice::Wsl => Some(BackendKind::Wsl),
            BackendChoice::Docker => Some(BackendKind::Docker),
        },
        ..Default::default()
    };
    let host = open_host(&ws.toolchain, &opts)?;
    let paths = PdkManager::with_host(host.clone())
        .paths(name, std_cell_lib, cancel)
        .with_context(|| {
            format!("locating PDK {name} (install it with `indie pdk install {name}`)")
        })?;
    if paths.liberty(Corner::Typical).is_empty() {
        bail!("PDK {name} has no typical-corner Liberty file");
    }
    let yosys = yosys_beside(ws, host.as_ref())?;
    Ok(PdkTarget { paths, yosys })
}

/// Yosys on the backend of `host`. The Docker backend gets the `/pdks` store mount that the
/// PDK host uses, because the project's own Docker settings may not mount it.
fn yosys_beside(ws: &Workspace, host: &dyn LinuxHost) -> Result<ResolvedTool> {
    let backend: Arc<dyn Backend> = if host.kind() == BackendKind::Docker {
        let docker = ws.project.manifest.backends.docker.as_ref();
        let mut cfg = DockerConfig::from_section(docker, ws.project.root());
        if !cfg.mounts.iter().any(|(_, c, _)| c == "/pdks")
            && let Some(dir) = host.host_dir()
        {
            cfg.mounts.push((dir, "/pdks".into(), false));
        }
        Arc::new(DockerBackend::from_config(cfg))
    } else {
        ws.toolchain
            .backends()
            .into_iter()
            .find(|b| b.label() == host.label())
            .ok_or_else(|| anyhow!("backend {} is not in the toolchain", host.label()))?
    };
    let program = backend.which("yosys").ok_or_else(|| {
        anyhow!(
            "yosys is not installed in {}, where the PDK is",
            host.label()
        )
    })?;
    Ok(ResolvedTool {
        name: "yosys".into(),
        program,
        backend,
    })
}

/// Project-relative, '/'-separated path (falls back to the absolute path).
fn relative(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}
