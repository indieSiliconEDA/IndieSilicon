//! Managed installation of native tool bundles (OSS CAD Suite).
//!
//! `indie setup` downloads a pinned build (see `bundles.toml`), verifies its SHA-256,
//! extracts it into the tools directory and switches the active version with a pointer
//! file that `indie_exec::native` reads. Nothing from the archive is ever executed.
//!
//! The HTTP client is `reqwest::blocking`: call these functions from a plain thread (or
//! `spawn_blocking`), not from inside an async task.

pub mod bundles;
pub mod download;
pub mod engine;
pub mod engine_release;
pub mod error;
pub mod extract;
pub mod install;
pub mod prereqs;

pub use bundles::{Asset, Bundle, Bundles, host_platform};
pub use download::DownloadOptions;
pub use error::{Result, SetupError};
pub use install::{InstallInfo, InstallOptions, InstallReport, Installer, Progress, Status};
pub use prereqs::{Prerequisites, eqy_prerequisites};

/// The bundle `indie setup` installs by default.
pub const DEFAULT_BUNDLE: &str = "oss-cad-suite";
