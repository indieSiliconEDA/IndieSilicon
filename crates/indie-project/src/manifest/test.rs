//! `[test]`: cocotb (Python) testbenches.
//! Owner: 3A-cocotb. Keep `deny_unknown_fields`, and give every field a default so
//! existing projects still load.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::Simulator;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TestSection {
    /// Python test modules as file globs relative to the project root. The module name is
    /// the file stem and its directory is put on `PYTHONPATH`.
    #[serde(default = "default_test_modules")]
    pub modules: Vec<String>,
    /// HDL top-level module. Defaults to `[project] top`.
    #[serde(default)]
    pub toplevel: Option<String>,
    /// `icarus` or `verilator`. Defaults to `[sim] simulator`, else `icarus`.
    #[serde(default)]
    pub simulator: Option<Simulator>,
    /// Extra environment variables for the cocotb run (for example `COCOTB_LOG_LEVEL`).
    #[serde(default)]
    pub extra_env: BTreeMap<String, String>,
    /// Wall-clock limit for the whole build-and-run, in seconds.
    #[serde(default = "default_test_timeout")]
    pub timeout_s: u64,
    /// Python interpreter that has cocotb installed (a path, or a program name found on
    /// `INDIE_TOOL_PATH`/`PATH`). Relative paths are resolved against the project root.
    /// When unset: `INDIE_PYTHON`, then `python3`, then `python`.
    #[serde(default)]
    pub python: Option<String>,
    /// Dump a waveform (`sim_build/*.fst`) during the run.
    #[serde(default)]
    pub waves: bool,
}

impl Default for TestSection {
    fn default() -> Self {
        Self {
            modules: default_test_modules(),
            toplevel: None,
            simulator: None,
            extra_env: BTreeMap::new(),
            timeout_s: default_test_timeout(),
            python: None,
            waves: false,
        }
    }
}

fn default_test_modules() -> Vec<String> {
    vec!["tests/test_*.py".into()]
}

fn default_test_timeout() -> u64 {
    300
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_table_gets_defaults() {
        let s: TestSection = toml::from_str("").unwrap();
        assert_eq!(s, TestSection::default());
        assert_eq!(s.modules, ["tests/test_*.py"]);
        assert_eq!(s.timeout_s, 300);
    }

    #[test]
    fn full_section_parses_and_typos_fail() {
        let s: TestSection = toml::from_str(
            r#"
modules = ["verif/*.py"]
toplevel = "uart"
simulator = "verilator"
timeout_s = 60
python = ".venv/Scripts/python.exe"
waves = true
extra_env = { COCOTB_LOG_LEVEL = "DEBUG" }
"#,
        )
        .unwrap();
        assert_eq!(s.simulator, Some(Simulator::Verilator));
        assert_eq!(s.extra_env["COCOTB_LOG_LEVEL"], "DEBUG");
        assert!(toml::from_str::<TestSection>("module = []").is_err());
    }
}
