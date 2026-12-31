<p align="center"><img src="brand/og-image.png" alt="IndieSilicon: three EUV rays falling on a die on a silicon wafer" width="640"></p>

# IndieSilicon

**Chip design for everyone.**

Anyone who wants to design a chip can do it with IndieSilicon. You write Verilog (the code
that describes a chip) and it takes you from that text file to a finished layout (GDS) with free,
open tools, on your own laptop. No licence, no account, and you do not need to be a chip engineer
to start: a staged desktop app, a built-in AI guide and learning PDKs to practise on show you the
way. The `indie` CLI, CI and MCP are there when you want to script it.

Under the hood it drives the open EDA toolchain (Icarus, Verilator, Yosys, SymbiYosys,
OpenROAD, KLayout, ...) through one project file, one CLI, a desktop app, and an AI agent.

> [**Download IndieSilicon Studio 0.2.0 for Windows**](https://github.com/indieSiliconEDA/IndieSilicon/releases/tag/app-0.2.0).
> The release includes IndieHarness. One-click setup installs the tools, WSL2 engine, and
> selected PDKs. The installer is unsigned. See the [code signing policy](CODE_SIGNING_POLICY.md).
>
> **The whole thing on one page:** [docs/OVERVIEW.md](docs/OVERVIEW.md).

## What it does

| Command | What |
|---|---|
| `indie new`, `lint`, `sim`, `synth` | create a project; Verilator or Icarus lint; simulate; Yosys synthesis |
| `indie test`, `wave`, `fmt` | cocotb tests, waveform queries, Verilog formatting |
| `indie formal`, `equiv` | SymbiYosys proofs, RTL-versus-netlist equivalence |
| `indie pdk`, `sta`, `gls`, `schematic` | PDKs, static timing, gate-level simulation, schematics |
| `indie flow`, `signoff`, `tapeout` | RTL to GDS, signoff checks and gate, shuttle package |
| `indie optimize`, `debug`, `bench` | IndieHarness campaigns, local failure history, RTL debugging and model benchmarks |
| `indie runs`, `status`, `info` | run history and diffs, project state |
| `indie ask`, `build`, `chats` | AI agent, Autopilot (prompt to signoff), saved chats |
| `indie model` | local model status, catalogue, download |
| `indie mcp`, `lsp` | MCP server, language server |
| `indie setup`, `engine`, `doctor` | install managed tools and the engine, show what was found |

The desktop app (`app/`, Tauri) is a staged workspace over the same operations.

## Quick start

```sh
cargo install --path crates/indie-cli     # installs the `indie` binary

indie new my_counter
cd my_counter
indie doctor     # which tools are available, and from which backend
indie lint       # Verilator (or Icarus) lint
indie sim        # compile and run the testbench → PASS/FAIL, waves in runs/sim/<time>/
indie synth      # generic Yosys synthesis with cell statistics
```

Every command accepts `--json` for scripts, CI and agents, and writes an immutable run
directory (`runs/<op>/<timestamp>/`) with the full log and a `run.json` record.

## IndieHarness

IndieHarness runs physical-design experiments for standard LibreLane projects.
Open a project in Studio and choose **Implement → Flow → Optimization**, or start
with `indie optimize plan`. A local worker runs a baseline and isolated trials
within the approved budget. Reopen Studio or use `indie optimize status` to
reconnect and review timing, power, area and verification changes.

- Compare trials against the baseline or against each other. Configured
  functional checks can block qualification. Confirm the trial you choose in a
  clean run, then review and approve the settings diff.
- Reuse validated checkpoints for supported post-global-route settings. The
  worker starts a fresh flow when a checkpoint cannot be validated.
- Import project bug logs for local keyword and EDA concept search. The
  `pd` MCP profile exposes memory, campaign status and trial comparisons.
- Run trusted custom LibreLane recipes explicitly with `indie flow --recipe`.
  Compare archived results with `indie optimize compare`, trace RTL drivers with
  `indie debug`, and measure model-assisted diagnosis with `indie bench`.

See the [IndieHarness guide](site/src/indieharness.md) for commands, verification
setup, and the scope of custom-flow support. The [0.2.0 release notes](docs/releases/0.2.0.md)
summarize the Windows update.

## Getting the tools

IndieSilicon wraps existing tools. `indie setup` can install a pinned OSS CAD Suite; otherwise it
looks for each tool itself.
It looks for each tool in this order:

1. `INDIE_TOOL_PATH` (a PATH-style list of directories)
2. An [OSS CAD Suite](https://github.com/YosysHQ/oss-cad-suite-build) install, via
   `INDIE_OSS_CAD_SUITE` or the default location (`%LOCALAPPDATA%\indie\oss-cad-suite` on
   Windows, `~/.local/share/indie/oss-cad-suite` elsewhere)
3. `PATH`, then common install folders
4. **On Windows:** inside your WSL2 distro (the first one that isn't Docker's, or
   `INDIE_WSL_DISTRO`)

The quickest way to get Yosys on any OS is `pip install yowasp-yosys`, which IndieSilicon
detects automatically.

Force a backend per tool in `indie.toml`:

```toml
[backends]
verilator = "wsl"     # auto | native | wsl | docker
```

## Repository layout

| Path | What |
|---|---|
| `crates/indie-project` | `indie.toml` schema, source discovery, templates |
| `crates/indie-exec` | Execution backends (native, WSL), tool resolution, process control |
| `crates/indie-tools` | Tool knowledge and output parsers → unified diagnostics |
| `crates/indie-core` | Operations (doctor, lint, sim, synth) and run records |
| `crates/indie-cli` | The `indie` binary |
| `docs/adr` | Architecture decision records |

## Development

```sh
cargo test --workspace                 # unit tests
cargo test --workspace -- --ignored    # tests that call real tools
cargo clippy --workspace --all-targets -- -D warnings
```

## Contributors

- Priyanuj Boruah, creator and maintainer ([@Nukebyt](https://github.com/Nukebyt)).

## Contact

Questions, bugs and ideas: open an [issue](https://github.com/indieSiliconEDA/IndieSilicon/issues) or [discussion](https://github.com/indieSiliconEDA/IndieSilicon/discussions), or write to indiesilicon@gmail.com.

## License

Apache-2.0. The tools IndieSilicon drives have their own licences and are run as separate
programs.
