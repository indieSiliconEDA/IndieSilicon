//! `[equiv]`: EQY equivalence checking (gold = RTL, gate = synthesized netlist).
//! Owner: 4B-equiv.

use serde::{Deserialize, Serialize};

/// Which EQY strategy proves the partitions equivalent.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum EquivStrategy {
    /// `use sby`: SymbiYosys bounded/unbounded model checking per partition (handles
    /// sequential differences).
    #[default]
    Sby,
    /// `use sat`: combinational SAT per partition (fast, needs matching registers).
    Sat,
}

impl EquivStrategy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sby => "sby",
            Self::Sat => "sat",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EquivSection {
    /// The netlist to check against the RTL: `"latest-synth"` (the newest
    /// `runs/synth/<ts>/netlist.v`; `indie equiv` runs synthesis first when there is none
    /// or the RTL changed since) or a project-relative path to a Verilog netlist.
    #[serde(default = "default_gate")]
    pub gate: String,
    #[serde(default)]
    pub strategy: EquivStrategy,
    /// Wall-clock limit for the `eqy` run.
    #[serde(default = "default_timeout_s")]
    pub timeout_s: u64,
    /// Proof depth passed to the strategy (`depth N`). EQY's own default when unset.
    #[serde(default)]
    pub depth: Option<u32>,
}

pub const LATEST_SYNTH: &str = "latest-synth";

fn default_gate() -> String {
    LATEST_SYNTH.to_string()
}

fn default_timeout_s() -> u64 {
    600
}

impl Default for EquivSection {
    fn default() -> Self {
        Self {
            gate: default_gate(),
            strategy: EquivStrategy::default(),
            timeout_s: default_timeout_s(),
            depth: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_section_gets_defaults() {
        let s: EquivSection = toml::from_str("").unwrap();
        assert_eq!(s, EquivSection::default());
        assert_eq!(s.gate, "latest-synth");
        assert_eq!(s.strategy, EquivStrategy::Sby);
    }

    #[test]
    fn parses_fields_and_rejects_unknown_keys() {
        let s: EquivSection = toml::from_str(
            "gate = \"build/net.v\"\nstrategy = \"sat\"\ntimeout_s = 30\ndepth = 8\n",
        )
        .unwrap();
        assert_eq!(s.strategy, EquivStrategy::Sat);
        assert_eq!(s.depth, Some(8));
        assert!(toml::from_str::<EquivSection>("gat = \"x\"").is_err());
        assert!(toml::from_str::<EquivSection>("strategy = \"magic\"").is_err());
    }
}
