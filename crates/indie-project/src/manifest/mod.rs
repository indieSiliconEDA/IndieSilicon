//! The `indie.toml` schema. Unknown keys are rejected so a typo fails loudly instead of
//! silently doing nothing (ADR-003). Each section lives in its own file so parallel tasks
//! can extend their section without touching the others (docs/agents/README.md).

mod agent;
mod backends;
mod constraints;
mod equiv;
mod flow;
mod formal;
mod lint;
mod pdk;
mod project;
mod sim;
mod sources;
mod synth;
mod tapeout;
mod test;

pub use agent::*;
pub use backends::*;
pub use constraints::*;
pub use equiv::*;
pub use flow::*;
pub use formal::*;
pub use lint::*;
pub use pdk::*;
pub use project::*;
pub use sim::*;
pub use sources::*;
pub use synth::*;
pub use tapeout::*;
pub use test::*;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub project: ProjectSection,
    #[serde(default)]
    pub sources: Sources,
    #[serde(default)]
    pub sim: Option<SimSection>,
    #[serde(default)]
    pub lint: LintSection,
    #[serde(default)]
    pub synth: SynthSection,
    /// Per-tool backend override, e.g. `verilator = "wsl"`.
    #[serde(default)]
    pub backends: BackendsSection,
    #[serde(default)]
    pub pdk: Option<PdkSection>,
    #[serde(default)]
    pub constraints: Option<ConstraintsSection>,
    #[serde(default)]
    pub flow: Option<FlowSection>,
    #[serde(default)]
    pub tapeout: Option<TapeoutSection>,
    /// cocotb testbenches (3A).
    #[serde(default)]
    pub test: Option<TestSection>,
    /// Formal verification (4A).
    #[serde(default)]
    pub formal: Option<FormalSection>,
    /// Equivalence checking (4B).
    #[serde(default)]
    pub equiv: Option<EquivSection>,
    #[serde(default)]
    pub optimization: OptimizationSection,
    /// AI agent settings (1A).
    #[serde(default)]
    pub agent: Option<AgentSection>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OptimizationSection {
    /// Additional project-relative test inputs, such as vectors or Python helpers.
    #[serde(default)]
    pub verification_inputs: Vec<String>,
    /// Project-relative functional cell and macro models, in compile order.
    /// Setting this list requires running the project's testbench against every routed netlist.
    #[serde(default)]
    pub routed_cell_models: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimal_manifest_gets_defaults() {
        let m: Manifest = toml::from_str("[project]\nname = \"x\"\ntop = \"x\"\n").unwrap();
        assert_eq!(m.sources.rtl, default_rtl_globs());
        assert_eq!(m.lint.tool, LintTool::Auto);
        assert!(m.sim.is_none());
        assert_eq!(m.project.schema, 1);
    }

    #[test]
    fn wave1_sections_parse_as_empty_tables_and_reject_unknown_keys() {
        let base = "[project]
name = \"x\"
top = \"x\"
";
        let m: Manifest = toml::from_str(&format!(
            "{base}[test]
[formal]
[equiv]
[agent]
"
        ))
        .unwrap();
        assert!(m.test.is_some() && m.formal.is_some() && m.equiv.is_some() && m.agent.is_some());
        for section in ["test", "formal", "equiv", "agent"] {
            let bad = format!(
                "{base}[{section}]
not_a_field = 1
"
            );
            assert!(toml::from_str::<Manifest>(&bad).is_err(), "[{section}]");
        }
    }

    #[test]
    fn unknown_keys_are_rejected() {
        let err = toml::from_str::<Manifest>(
            "[project]\nname = \"x\"\ntop = \"x\"\n[sim]\ntestbench=[]\ntop=\"t\"\nsimulater=\"icarus\"\n",
        )
        .unwrap_err();
        assert!(err.to_string().contains("simulater"), "{err}");
    }

    #[test]
    fn full_manifest_parses() {
        let src = r#"
[project]
name = "uart_tx"
top = "uart_tx"

[sources]
rtl = ["rtl/*.v"]
include_dirs = ["rtl/include"]
defines = { WIDTH = "8" }

[sim]
simulator = "verilator"
testbench = ["tb/tb.v"]
top = "tb"

[lint]
tool = "icarus"

[backends]
verilator = "wsl"

[pdk]
name = "sky130A"
std_cell_lib = "sky130_fd_sc_hd"

[constraints]
clock_port = "clk"
clock_period_ns = 20.0

[flow]
engine = "auto"

[tapeout]
shuttle = "tinytapeout"
"#;
        let m: Manifest = toml::from_str(src).unwrap();
        assert_eq!(m.sim.as_ref().unwrap().simulator, Simulator::Verilator);
        assert_eq!(m.backends.get("verilator"), Some(BackendChoice::Wsl));
        assert_eq!(m.sources.defines["WIDTH"], "8");
        assert_eq!(m.constraints.unwrap().clock_period_ns, 20.0);
    }
}
