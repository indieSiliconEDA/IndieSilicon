//! `[synth]`.
//! Owner: core (Phase 0); 5B-pdk-synth extends it.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct SynthSection {
    /// Read sources with yosys-slang instead of the built-in Verilog frontend.
    #[serde(default)]
    pub slang: bool,
}
