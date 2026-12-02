//! `indie doctor`: which backends exist, and which tools each provides, with versions.

use std::path::Path;
use std::time::Duration;

use indie_exec::{Arg, CancelToken, Toolchain};
use indie_tools::{Stage, TOOLS, first_version_line};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct BackendStatus {
    pub label: String,
    pub available: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolStatus {
    pub name: &'static str,
    pub purpose: &'static str,
    pub stage: Stage,
    pub phase: u8,
    pub found: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DoctorReport {
    pub backends: Vec<BackendStatus>,
    pub tools: Vec<ToolStatus>,
}

impl DoctorReport {
    /// True when everything Phase 0 needs to simulate is present.
    pub fn can_simulate(&self) -> bool {
        ["iverilog", "vvp"]
            .iter()
            .all(|n| self.tools.iter().any(|t| t.name == *n && t.found))
    }
}

/// Probes all known tools in parallel (WSL calls take ~1 s each).
pub fn run(toolchain: &Toolchain) -> DoctorReport {
    let backends = toolchain
        .backends()
        .iter()
        .map(|b| BackendStatus {
            label: b.label(),
            available: b.is_available(),
        })
        .collect();

    let tools = std::thread::scope(|s| {
        let handles: Vec<_> = TOOLS
            .iter()
            .map(|spec| s.spawn(move || probe(toolchain, spec)))
            .collect();
        handles
            .into_iter()
            .zip(TOOLS)
            .map(|(h, spec)| h.join().unwrap_or_else(|_| missing(spec)))
            .collect()
    });

    DoctorReport { backends, tools }
}

fn missing(spec: &indie_tools::ToolSpec) -> ToolStatus {
    ToolStatus {
        name: spec.name,
        purpose: spec.purpose,
        stage: spec.stage,
        phase: spec.phase,
        found: false,
        backend: None,
        program: None,
        version: None,
    }
}

fn probe(toolchain: &Toolchain, spec: &indie_tools::ToolSpec) -> ToolStatus {
    let Ok(tool) = toolchain.resolve(spec.name) else {
        return missing(spec);
    };
    let args: Vec<Arg> = spec.version_args.iter().map(|a| Arg::from(*a)).collect();
    // Version commands don't touch files; any existing directory works as cwd.
    let cwd = std::env::temp_dir();
    let version = tool
        .run(
            &args,
            Path::new(&cwd),
            Some(Duration::from_secs(20)),
            &CancelToken::new(),
            &|_, _| {},
        )
        .ok()
        .and_then(|o| first_version_line(&o.stdout, &o.stderr));
    ToolStatus {
        backend: Some(tool.backend.label()),
        program: Some(tool.program.clone()),
        version,
        found: true,
        ..missing(spec)
    }
}
