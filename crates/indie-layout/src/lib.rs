//! KLayout launch and remote control.
//!
//! * [`KLayout::locate`] finds a native KLayout (WSLg only as a warned fallback).
//! * [`KLayout::launch`] starts the GUI with the bridge macro (`engine/klayout/indie_bridge.py`)
//!   and returns a [`Session`]: typed commands (open, zoom, load_rdb, select_marker,
//!   highlight_box, screenshot), a timeout on each call, events, and the whole process tree
//!   killed when the session is dropped.
//! * [`KLayout::thumbnail`] renders a PNG in batch mode (`-zz`), no window.
//!
//! The wire protocol is documented in [`protocol`]; the Python side lives in `engine/klayout/`.

mod error;
#[cfg(any(test, feature = "test-util"))]
pub mod fake;
pub mod instances;
mod locate;
pub mod probe;
pub mod protocol;
mod run;
mod scripts;
mod session;
mod thumbnail;

pub use error::LayoutError;
pub use locate::{KLayout, Origin};
pub use probe::{Launcher, Opened, Picked, Polled, Probe, Shown, ShownBy, Status};
pub use run::RunFiles;
pub use scripts::{BRIDGE_SCRIPT, THUMBNAIL_SCRIPT};
pub use session::{LaunchOptions, Session};
pub use thumbnail::{ThumbnailOptions, ThumbnailResult};

pub use indie_exec::CancelToken;
