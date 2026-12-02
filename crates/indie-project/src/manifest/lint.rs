//! `[lint]`.
//! Owner: core (Phase 0).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum LintTool {
    /// Verilator if available, otherwise Icarus.
    #[default]
    Auto,
    Verilator,
    Icarus,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct LintSection {
    #[serde(default)]
    pub tool: LintTool,
    /// Extra flags passed verbatim to the lint tool (as separate arguments).
    #[serde(default)]
    pub extra_args: Vec<String>,
}
