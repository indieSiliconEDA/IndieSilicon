# IndieSilicon

**Chip design for everyone.**

Anyone who wants to design chips can do it with IndieSilicon: students, self-taught makers, FPGA
hobbyists, software developers who are curious, researchers and small teams. It is a free,
open-source chip design environment. You write Verilog or SystemVerilog (RTL, the code that
describes a chip), and IndieSilicon takes it all the way to a finished layout (GDS): lint,
simulation, formal proofs, synthesis, place and route, signoff checks and a shuttle package. It
runs on your own laptop, with open tools, and Windows is a first-class platform.

What "everyone" means: nothing blocks you on cost (free, no account) or on hardware (a laptop is
enough), and you do not have to know the tools first (one project, a staged app, an AI guide and
learning PDKs). It is a promise of access, not of outcomes. Only the Fab PDKs, a clean signoff and
a passed shuttle precheck lead to a chip you could submit; see
[ADR 023](adr/023-positioning-chip-design-for-everyone.md).

It does not reinvent the EDA tools. It drives the proven open ones (Icarus Verilog, Verilator,
cocotb, Yosys, SymbiYosys, EQY, OpenROAD, LibreLane, OpenROAD-flow-scripts, KLayout, Magic,
Netgen, Surfer), reads their output, and gives you one project, one workflow and one place to
see what happened.

Licence: Apache-2.0. No account, no paid tier, no telemetry.

---

## Four ways to use it

| Way | What it is |
|---|---|
| **Desktop app** | A staged workspace (Design, Verify, Synthesize, Implement, Analyze) with an editor, waveforms, schematics, layout and an AI assistant. Windows installer available. |
| **`indie` CLI** | Every operation is a command, and every command supports `--json`. The app adds no logic the CLI lacks. |
| **CI** | A GitHub Action runs lint, sim, test, formal, equiv and synth and puts diagnostics on the pull request. |
| **AI agents** | A built-in assistant and autopilot, plus `indie mcp`, which serves the same tools to Claude Code or any MCP client. |

---

## The workflow, stage by stage

| Stage | What you get | Done when |
|---|---|---|
| **1. Design** | Files, a code editor with a language server (markers, hover, go to definition), formatting on save, hierarchy search, and the clock and PDK in `indie.toml`. | `indie lint` reports no errors. |
| **2. Verify** | Lint (Verilator or Icarus), simulation, cocotb tests, a built-in waveform viewer, coverage, formal proofs (SymbiYosys) and gate-level simulation. | The testbench passes and the proofs hold. |
| **3. Synthesize** | Yosys synthesis, a clickable schematic, cell and area statistics, pre-layout timing, the PDK manager and RTL-versus-netlist equivalence (EQY). | Synthesis succeeds and the netlist matches the RTL. |
| **4. Implement** | RTL to layout with LibreLane or OpenROAD-flow-scripts, shown as a live flow graph (run to, rerun from or skip a step), a settings editor and a KLayout layout viewer. | The flow's own checks pass. |
| **5. Analyze** | A signoff dashboard (DRC, LVS, timing at every corner, antenna, slew, IR drop, power), an HTML report, run comparison and a shuttle package. | `indie signoff` says READY on a Fab PDK. |

**Cross-probing** ties it together: click a signal, net, cell, DRC marker or timing path and jump
to the source line, the waveform, the schematic or the spot in the layout.

---

## Feature list

### Project and runs
- **One project file:** `indie.toml` holds sources, top module, clock, PDK and flow settings.
  `indie new` creates a project from a template.
- **Run history:** every run is an immutable folder (`runs/<op>/<time>/`) with the full log and
  a `run.json` record. `indie runs diff` compares two runs.
- **One diagnostic format:** errors and warnings from every tool become the same list, with file
  and line, in the CLI, the app and the agent.

### Tools and setup
- **Pinned versions:** tool versions are locked and hash-checked, never "latest".
- **Three backends:** tools run natively, inside WSL2 or in Docker. `indie doctor` shows which
  tool was found where.
- **Set up everything:** on Windows, the app's setup wizard installs the native tools (OSS CAD
  Suite) and the **engine**, a separate pinned Linux system for layout tools (OpenROAD, KLayout,
  Magic, Netgen). It never touches your own WSL distro. Lint, simulation, formal and synthesis
  work without the engine; place and route and signoff need it.
- **Cancellable:** every long job can be stopped, and it stops the whole process tree.

### PDKs
| Class | PDKs | What you can do |
|---|---|---|
| **Fab** | sky130 (130 nm), gf180mcuD (180 nm), ihp-sg13g2 (130 nm); icsprout55 (55 nm, experimental) | Full flow, signoff and shuttle package. |
| **Learning** | ASAP7 (7 nm), Nangate45, GT2N (2 nm), OSU025 | Full flow to learn and explore. Always marked "Predictive PDK, not manufacturable", with no tapeout option. |

`indie pdk install | verify | remove` manages them.

### Signoff and tapeout
- **A hard gate:** "ready" means DRC clean, LVS clean, timing met at all corners, no slew, cap or
  fanout violations, antenna clean, and the shuttle precheck passing. A check that did not run
  counts as a fail. No flag skips the gate.
- **Shuttle packages:** `indie tapeout` builds a submission package for Tiny Tapeout,
  wafer.space (GF180) or IHP, with each shuttle's checklist, deadlines and prices.
- **Honest results:** a clean report is for you; the shuttle's own checks decide what is accepted.

### AI assistant
- **Your choice of model:** Claude with your own API key, a local model through Ollama (nothing
  leaves your machine), or any OpenAI-compatible server (OpenAI, Gemini, OpenRouter, ...). Keys stay
  in the OS keychain.
- **Chat tabs:** each tab is its own conversation with its own model, and background tabs keep
  answering.
- **Guided local setup:** the app suggests a model that fits your RAM and GPU, shows its licence
  and size, and downloads only when you click (with cancel and resume). No model is bundled.
- **On a leash:** 21 allowlisted tools, no shell, no paths outside the project. Every file change
  is shown as a diff that you apply or reject.
- **Answers with sources:** questions about the app cite the docs and your latest runs.
- **Chat history:** chats are saved in the project (`.indie/chats/`, not committed) and can be
  continued later.

### Autopilot
Describe a block ("a UART transmitter, 8N1") or point at your own RTL. A fixed pipeline runs
lint → sim → formal → synth → flow → signoff. The model only writes and repairs RTL. It never
picks the next step, and you approve every file before it is written. Limits on repairs, steps,
time and tokens stop runaway runs. Start it from the Autopilot tab, by typing
`/autopilot <what to build>` in the chat, or with `indie build "<prompt>"`.

### For developers
- **MCP server:** `indie mcp` gives Claude Code and other MCP clients the same 21 tools under the
  same limits.
- **Language server:** `indie lsp` for editors.
- **Scriptable:** `--json` on every command, plus exit codes 0 (pass), 1 (design failed) and
  2 (could not run).

---

## Quick start

```sh
indie new my_counter
cd my_counter
indie doctor     # which tools were found, and where
indie lint
indie sim        # PASS/FAIL, waves in runs/sim/<time>/
indie synth
```

Or install the desktop app, open it, and press **Set up everything**.

---

## What it is not

- It is not a commercial EDA suite: there is no UVM and no full SVA support.
- The manufacturable open PDKs are 130 to 180 nm class, so this is not a path to advanced nodes.
- Small local AI models make mistakes, so read what you approve.
- It is early software. The Windows installer is not code-signed yet, and some paths have had
  only a few real end-to-end runs.

---

## Learn more

- Docs: `site/` (getting started, five tutorials from first simulation to Tiny Tapeout, concepts,
  CLI reference)
- Design decisions: `docs/adr/`
- Roadmap and status: `ROADMAP.md`, `docs/STATUS.md`
