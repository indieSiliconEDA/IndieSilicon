//! `[sim]`: plain-testbench simulation.
//! Owner: core (Phase 0); 3B-coverage adds coverage fields.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Simulator {
    #[default]
    Icarus,
    Verilator,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SimSection {
    #[serde(default)]
    pub simulator: Simulator,
    /// Testbench files (globs allowed), relative to the project root.
    pub testbench: Vec<String>,
    /// Testbench top module.
    pub top: String,
    #[serde(default = "default_sim_timeout")]
    pub timeout_s: u64,
    /// Collect line and toggle coverage (Verilator only). `indie sim --coverage` turns it on
    /// for one run.
    #[serde(default)]
    pub coverage: bool,
}

fn default_sim_timeout() -> u64 {
    300
}
