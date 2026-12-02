//! `[project]`: name, top module, schema version.
//! Owner: core (Phase 0).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ProjectSection {
    pub name: String,
    /// Top-level design module (not the testbench).
    pub top: String,
    #[serde(default = "default_schema")]
    pub schema: u32,
}

fn default_schema() -> u32 {
    1
}
