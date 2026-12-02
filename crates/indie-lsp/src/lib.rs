//! Language server bridge for IndieSilicon (task 2B).
//!
//! [`LspBridge`] runs `slang-server` on whichever backend has it (native, WSL, Docker),
//! speaks Content-Length framed JSON-RPC to it, and translates every path and URI between
//! the server's view and the client's (host) view, so an editor on Windows gets
//! diagnostics, hover, go-to-definition and completion for a server running in WSL.
//! [`serve`] exposes the bridge on stdio (`indie lsp`). [`fmt`] is `indie fmt` (Verible).

pub mod bridge;
pub mod config;
pub mod docs;
pub mod fmt;
pub mod framing;
pub mod serve;
pub mod translate;
pub mod uri;

pub use bridge::{BridgeOptions, BridgeState, LspBridge, LspError, SERVER_TOOL, ServerSpec};
pub use config::{ConfigOutcome, SlangConfig};
pub use serve::serve;
pub use translate::{BackendMapper, PathMapper, Translator};
