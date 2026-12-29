//! Subcommands. One file per command; each exports `Args` (clap) and
//! `run(ctx, args) -> Result<bool>` (true = success, false = ran but failed).
//!
//! Commands that later tasks implement already exist as hidden stubs: the owning task
//! fills in its own file and removes `hide = true` from its `Args` struct there. Nobody
//! needs to edit this file for that.

mod agent;
mod ask;
mod auth;
mod bench;
mod build;
mod chats;
mod ci;
mod constraints;
mod debug;
mod diagnostics;
mod docs;
mod doctor;
mod engine;
mod equiv;
mod eval;
mod flow;
mod fmt;
mod formal;
mod guide;
mod hierarchy;
mod info;
mod layout;
mod lsp;
mod mcp;
mod model;
mod new;
mod ops;
mod optimize;
mod pdk;
mod runs;
mod schematic;
mod setup;
mod share;
mod signoff;
mod sta;
mod status;
mod tapeout;
mod templates;
mod test;
mod wave;

use std::path::PathBuf;

use anyhow::Result;
use clap::Subcommand;
use indie_core::{CancelToken, EventSink, RunRecord, Workspace};

use crate::output::Printer;

/// Global options and output, passed to every command.
#[allow(dead_code)] // `json`/`quiet` are for commands that print their own output (Wave 1+).
pub struct Ctx {
    pub dir: PathBuf,
    pub json: bool,
    pub quiet: bool,
    pub printer: Printer,
}

#[derive(Subcommand)]
pub enum Command {
    /// Create a new project from a template.
    New(new::Args),
    /// List project templates.
    Templates(templates::Args),
    /// Show available backends and tools.
    Doctor(doctor::Args),
    /// Write a zip of versions, doctor output and logs for bug reports.
    Diagnostics(diagnostics::Args),
    /// Lint the design sources.
    Lint(ops::LintArgs),
    /// Compile and run the testbench.
    Sim(ops::SimArgs),
    /// Run generic Yosys synthesis and report cell statistics.
    Synth(ops::SynthArgs),
    /// Ask the AI agent about this project.
    Ask(ask::Args),
    /// Build a design with the autopilot: fixed pipeline, a model that writes and repairs RTL.
    Build(build::Args),
    /// Manage the AI provider API key.
    Auth(auth::Args),
    /// Check the local model server used by `indie ask --provider local`.
    Agent(agent::Args),
    /// Set up the local assistant model: Ollama, model download, context window.
    Model(model::Args),
    /// Serve this project's tools over MCP (stdio).
    Mcp(mcp::Args),
    /// Run the SystemVerilog language server bridge (stdio).
    Lsp(lsp::Args),
    /// Format Verilog/SystemVerilog sources.
    Fmt(fmt::Args),
    /// Run cocotb testbenches.
    Test(test::Args),
    /// Inspect waveforms from runs.
    Wave(wave::Args),
    /// Run formal verification (SymbiYosys).
    Formal(formal::Args),
    /// Pre-layout static timing analysis of a mapped netlist (OpenSTA).
    Sta(sta::StaArgs),
    /// Gate-level simulation: the testbench against the synthesized netlist and PDK cell models.
    Gls(sta::GlsArgs),
    /// Check RTL against the synthesized netlist (EQY).
    Equiv(equiv::Args),
    /// Install managed tool bundles.
    Setup(setup::Args),
    /// WSL2, the engine distro or image, rollback, uninstall data.
    Engine(engine::Args),
    /// Manage PDKs.
    Pdk(pdk::Args),
    /// Open and control layouts in KLayout.
    Layout(layout::Args),
    /// Write an RTL-level netlist for the schematic viewer.
    Schematic(schematic::Args),
    /// Run the RTL-to-GDS flow.
    Flow(flow::Args),
    /// Plan and run isolated physical-design optimization campaigns.
    Optimize(optimize::Args),
    /// Query elaborated RTL, recorded waveforms and formal traces.
    Debug(debug::Args),
    /// Compare agent tool profiles on controlled chip-design tasks.
    Bench(bench::Args),
    /// Show or set the clock the flow times against ([constraints] of indie.toml).
    Constraints(constraints::Args),
    /// Signoff checks and the manufacturing-ready gate.
    Signoff(signoff::Args),
    /// Build a local shuttle package (Tiny Tapeout, wafer.space, IHP).
    Tapeout(tapeout::Args),
    /// List and compare past runs.
    Runs(runs::Args),
    /// List, show or delete the assistant chats saved in this project.
    Chats(chats::Args),
    Hierarchy(hierarchy::Args),
    Ci(ci::Args),
    /// Show the state of the five workflow stages.
    Status(status::Args),
    /// Show name, PDK, top module, language, last run and key numbers of the project.
    Info(info::Args),
    Share(share::Args),
    Docs(docs::Args),
    /// Search the documentation and your project's latest results (offline).
    Guide(guide::Args),
    /// Score a model on scripted app questions and design tasks (local and Claude alike).
    Eval(eval::Args),
}

pub fn run(ctx: &Ctx, command: &Command) -> Result<bool> {
    match command {
        Command::New(a) => new::run(ctx, a),
        Command::Templates(a) => templates::run(ctx, a),
        Command::Doctor(a) => doctor::run(ctx, a),
        Command::Diagnostics(a) => diagnostics::run(ctx, a),
        Command::Lint(a) => ops::lint(ctx, a),
        Command::Sim(a) => ops::sim(ctx, a),
        Command::Synth(a) => ops::synth(ctx, a),
        Command::Ask(a) => ask::run(ctx, a),
        Command::Build(a) => build::run(ctx, a),
        Command::Auth(a) => auth::run(ctx, a),
        Command::Agent(a) => agent::run(ctx, a),
        Command::Mcp(a) => mcp::run(ctx, a),
        Command::Model(a) => model::run(ctx, a),
        Command::Lsp(a) => lsp::run(ctx, a),
        Command::Fmt(a) => fmt::run(ctx, a),
        Command::Test(a) => test::run(ctx, a),
        Command::Wave(a) => wave::run(ctx, a),
        Command::Formal(a) => formal::run(ctx, a),
        Command::Sta(a) => sta::sta(ctx, a),
        Command::Gls(a) => sta::gls(ctx, a),
        Command::Equiv(a) => equiv::run(ctx, a),
        Command::Setup(a) => setup::run(ctx, a),
        Command::Engine(a) => engine::run(ctx, a),
        Command::Pdk(a) => pdk::run(ctx, a),
        Command::Layout(a) => layout::run(ctx, a),
        Command::Schematic(a) => schematic::run(ctx, a),
        Command::Flow(a) => flow::run(ctx, a),
        Command::Optimize(a) => optimize::run(ctx, a),
        Command::Debug(a) => debug::run(ctx, a),
        Command::Bench(a) => bench::run(ctx, a),
        Command::Constraints(a) => constraints::run(ctx, a),
        Command::Signoff(a) => signoff::run(ctx, a),
        Command::Tapeout(a) => tapeout::run(ctx, a),
        Command::Runs(a) => runs::run(ctx, a),
        Command::Chats(a) => chats::run(ctx, a),
        Command::Hierarchy(a) => hierarchy::run(ctx, a),
        Command::Ci(a) => ci::run(ctx, a),
        Command::Status(a) => status::run(ctx, a),
        Command::Info(a) => info::run(ctx, a),
        Command::Share(a) => share::run(ctx, a),
        Command::Docs(a) => docs::run(ctx, a),
        Command::Guide(a) => guide::run(ctx, a),
        Command::Eval(a) => eval::run(ctx, a),
    }
}

/// The error a stub command returns until its task implements it. (No stub is left after 8A,
/// but later phases add commands the same way.)
#[allow(dead_code)]
pub fn not_implemented(task: &str) -> anyhow::Error {
    anyhow::anyhow!("not implemented yet (task {task}; see docs/agents/prompts/{task}.md)")
}

/// A cancel token that Ctrl+C triggers, so a run's process tree is killed instead of
/// orphaned. Call at most once per process.
pub fn cancel_on_ctrl_c() -> CancelToken {
    let cancel = CancelToken::new();
    let on_ctrl_c = cancel.clone();
    let _ = ctrlc::set_handler(move || on_ctrl_c.cancel());
    cancel
}

pub type Op = fn(&Workspace, CancelToken, EventSink<'_>) -> Result<RunRecord>;

/// Opens the workspace, runs a `Workspace` operation with streamed output and Ctrl+C
/// cancellation, prints the record. The standard shape for run-producing commands.
pub fn run_operation(ctx: &Ctx, op: Op) -> Result<bool> {
    let ws = Workspace::open(&ctx.dir)?;
    let cancel = cancel_on_ctrl_c();
    let record = op(&ws, cancel, &|e| ctx.printer.event(e))?;
    ctx.printer.record(&ws.project, &record);
    Ok(record.ok)
}
