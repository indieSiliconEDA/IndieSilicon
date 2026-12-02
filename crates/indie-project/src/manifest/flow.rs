//! `[flow]`.
//! Owner: W3-contracts / 6A-librelane.
//!
//! ```toml
//! [flow]
//! engine = "auto"          # "auto" (follow the PDK), "librelane" or "orfs"
//!
//! [flow.config]            # passed through to the engine as its own configuration
//! FP_CORE_UTIL = 40
//! CLOCK_PERIOD = 10.0
//! ```

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FlowSection {
    /// `auto` picks the engine the PDK catalogue names; `librelane` or `orfs` forces one.
    /// Unknown values are rejected when the flow starts (`indie_flow::select_engine`).
    #[serde(default = "default_flow_engine")]
    pub engine: String,
    /// Engine configuration, passed through unchanged (LibreLane variables or ORFS
    /// `config.mk` variables). indie.toml does not interpret the keys: the engine validates
    /// them, and the flow task reports the engine's own errors.
    #[serde(default)]
    pub config: toml::Table,
}

impl Default for FlowSection {
    fn default() -> Self {
        Self {
            engine: default_flow_engine(),
            config: toml::Table::new(),
        }
    }
}

fn default_flow_engine() -> String {
    "auto".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_defaults_to_auto_and_config_passes_through() {
        let s: FlowSection = toml::from_str("").unwrap();
        assert_eq!(s, FlowSection::default());
        assert_eq!(s.engine, "auto");

        let s: FlowSection = toml::from_str(
            "engine = \"orfs\"\n[config]\nFP_CORE_UTIL = 40\nname = \"x\"\n[config.nested]\na = [1, 2]\n",
        )
        .unwrap();
        assert_eq!(s.engine, "orfs");
        assert_eq!(s.config["FP_CORE_UTIL"].as_integer(), Some(40));
        assert_eq!(s.config["nested"]["a"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn unknown_flow_keys_are_still_rejected() {
        assert!(toml::from_str::<FlowSection>("engin = \"x\"").is_err());
    }
}
