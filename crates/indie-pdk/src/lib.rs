//! PDK catalogue, installation and path resolution (task 5A, ADR-010 and ADR-014).
//!
//! * [`Catalog`] / [`Pdk`]: the eight PDKs of ROADMAP 3.1 with pins, size, flow, class and
//!   licence. [`PdkClass::is_manufacturable`] is the single source of truth for whether the
//!   app may offer tapeout UI (CLAUDE.md rule 5).
//! * [`PdkManager`]: list, install (resumable), verify and remove PDKs inside a Linux backend
//!   (WSL distro, the engine container, or a Linux host) through `indie-exec`.
//! * [`paths::resolve`] / [`PdkManager::paths`]: the Liberty, LEF, tech LEF and GDS files of an
//!   installed PDK, discovered from the tree and never guessed.

pub mod catalog;
pub mod host;
pub mod manager;
pub mod parse;
pub mod paths;
pub mod render;

pub use catalog::{Catalog, CielSpec, Flow, InstallerKind, License, Meta, Pdk, PdkClass};
pub use host::{BackendHost, LinuxHost, OpenOptions, RunOpts, open_host};
pub use indie_exec::BackendKind;
pub use manager::{
    Check, Doctor, InstallOptions, InstallReport, PdkEvent, PdkManager, PdkStatus, RemoveReport,
    VerifyReport,
};
pub use paths::{Corner, Inventory, PdkPaths, env_prefix};

#[derive(Debug, thiserror::Error)]
pub enum PdkError {
    #[error("{0}")]
    Catalog(String),
    #[error("unknown PDK '{name}' (known: {known})")]
    UnknownPdk { name: String, known: String },
    #[error(
        "no Linux backend for PDK work ({0}). Install WSL2 with a distro, or build the engine image (engine/) and run Docker."
    )]
    NoLinuxBackend(String),
    #[error("{what}: {detail}")]
    HostCommand { what: String, detail: String },
    #[error("{tool} is not available in {host}. {hint}")]
    ToolMissing {
        tool: String,
        host: String,
        hint: String,
    },
    #[error("the PDK store {path} is not usable: {reason}")]
    UnsuitableStore { path: String, reason: String },
    #[error(
        "not enough disk space in {path}: about {need_gb:.1} GB needed, {free_gb:.1} GB free (pass --skip-space-check to try anyway)"
    )]
    InsufficientSpace {
        path: String,
        need_gb: f64,
        free_gb: f64,
    },
    #[error("{step} failed (exit {}): {tail}", code.map_or("none".to_string(), |c| c.to_string()))]
    CommandFailed {
        step: String,
        code: Option<i32>,
        tail: String,
    },
    #[error("cancelled")]
    Cancelled,
    #[error("{0} is not installed (run `indie pdk install {0}`)")]
    NotInstalled(String),
    #[error(
        "{pdk}: no {kind} file for standard cell library {lib} in the installed tree (looked for {}; nearby: {})",
        patterns.join(" | "),
        if near.is_empty() { "nothing".to_string() } else { near.join(", ") }
    )]
    PathNotFound {
        pdk: String,
        kind: String,
        lib: String,
        patterns: Vec<String>,
        near: Vec<String>,
    },
    #[error(transparent)]
    Exec(#[from] indie_exec::ExecError),
}
