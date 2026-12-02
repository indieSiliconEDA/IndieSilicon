//! Tool knowledge: which tools exist, how to ask their version, and parsers that turn
//! their output into [`Diagnostic`]s (ADR-004). Parsers are pure functions over text so
//! they can be tested against fixture logs without the tools installed.

pub mod cocotb;
pub mod coverage;
pub mod diag;
pub mod eqy;
pub mod iverilog;
pub mod opensta;
pub mod sby;
pub mod sim;
pub mod verilator;
pub mod yosys;

pub use diag::{Diagnostic, Severity};

/// What a tool is used for, shown by `indie doctor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Lint,
    Simulation,
    Formal,
    Synthesis,
    Physical,
    Signoff,
    Language,
    /// Waveform/schematic viewers.
    Debug,
    /// Runtimes and managers IndieSilicon itself relies on (Python, Docker, ciel).
    Infra,
}

#[derive(Debug, Clone, Copy)]
pub struct ToolSpec {
    pub name: &'static str,
    pub version_args: &'static [&'static str],
    pub stage: Stage,
    pub purpose: &'static str,
    /// Phase in which IndieSilicon starts using it (ROADMAP §5).
    pub phase: u8,
}

pub const TOOLS: &[ToolSpec] = &[
    ToolSpec {
        name: "iverilog",
        version_args: &["-V"],
        stage: Stage::Simulation,
        purpose: "Icarus Verilog compiler (4-state sim, lint fallback)",
        phase: 0,
    },
    ToolSpec {
        name: "vvp",
        version_args: &["-V"],
        stage: Stage::Simulation,
        purpose: "Icarus Verilog runtime",
        phase: 0,
    },
    ToolSpec {
        name: "verilator",
        version_args: &["--version"],
        stage: Stage::Lint,
        purpose: "Verilator lint and fast simulation",
        phase: 0,
    },
    ToolSpec {
        name: "yosys",
        version_args: &["-V"],
        stage: Stage::Synthesis,
        purpose: "Yosys synthesis",
        phase: 0,
    },
    ToolSpec {
        name: "slang-server",
        version_args: &["--version"],
        stage: Stage::Language,
        purpose: "SystemVerilog language server",
        phase: 2,
    },
    ToolSpec {
        name: "verible-verilog-format",
        version_args: &["--version"],
        stage: Stage::Language,
        purpose: "Verilog formatter",
        phase: 2,
    },
    ToolSpec {
        name: "sby",
        version_args: &["--help"],
        stage: Stage::Formal,
        purpose: "SymbiYosys formal verification",
        phase: 4,
    },
    ToolSpec {
        name: "eqy",
        version_args: &["--help"],
        stage: Stage::Formal,
        purpose: "Yosys equivalence checking",
        phase: 4,
    },
    ToolSpec {
        name: "openroad",
        version_args: &["-version"],
        stage: Stage::Physical,
        purpose: "OpenROAD place and route, OpenSTA",
        phase: 6,
    },
    ToolSpec {
        name: "klayout",
        version_args: &["-v"],
        stage: Stage::Signoff,
        purpose: "KLayout layout viewer, DRC/LVS",
        phase: 7,
    },
    ToolSpec {
        name: "magic",
        version_args: &["--version"],
        stage: Stage::Signoff,
        purpose: "Magic DRC and extraction",
        phase: 7,
    },
    ToolSpec {
        name: "netgen",
        version_args: &["-batch", "quit"],
        stage: Stage::Signoff,
        purpose: "Netgen LVS",
        phase: 7,
    },
    // Added by W0-contracts for Wave 1-2 tasks, so they don't edit this list.
    ToolSpec {
        name: "python3",
        version_args: &["--version"],
        stage: Stage::Infra,
        purpose: "Python runtime for cocotb testbenches",
        phase: 3,
    },
    ToolSpec {
        name: "verilator_coverage",
        version_args: &["--version"],
        stage: Stage::Simulation,
        purpose: "Verilator coverage reports",
        phase: 3,
    },
    ToolSpec {
        name: "slang",
        version_args: &["--version"],
        stage: Stage::Language,
        purpose: "slang SystemVerilog compiler (elaboration data)",
        phase: 3,
    },
    ToolSpec {
        name: "surfer",
        version_args: &["--version"],
        stage: Stage::Debug,
        purpose: "Surfer waveform viewer",
        phase: 3,
    },
    ToolSpec {
        name: "netlistsvg",
        version_args: &["--help"],
        stage: Stage::Debug,
        purpose: "Schematic rendering from Yosys JSON",
        phase: 5,
    },
    ToolSpec {
        name: "ciel",
        version_args: &["--version"],
        stage: Stage::Infra,
        purpose: "PDK version manager",
        phase: 5,
    },
    ToolSpec {
        name: "docker",
        version_args: &["--version"],
        stage: Stage::Infra,
        purpose: "Docker (engine image backend)",
        phase: 6,
    },
];

pub fn spec(name: &str) -> Option<&'static ToolSpec> {
    TOOLS.iter().find(|t| t.name == name)
}

/// First non-empty line of a version command's output, trimmed to something short.
pub fn first_version_line(stdout: &str, stderr: &str) -> Option<String> {
    stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.chars().take(100).collect())
}
