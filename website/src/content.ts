// Copy and facts for the page. Facts come from the repo (README.md, site/src/reference/cli.md,
// site/src/concepts/*.md, docs/ui-roadmap.md section 3). Where the count of something is shown, it is derived from the list.

export type Line = { text: string; cls?: "prompt" | "ok" | "warn" | "bad" | "dim"; pause?: number };

/** Shortened real output. Sources: site/src/tutorials/01-first-simulation.md and 03-first-gds.md (run on 2026-12-01).
 *  "..." marks lines left out. Nothing here is invented; numbers are copied from those runs. */
export const terminalScript: Line[] = [
  { text: "$ indie new my_counter", cls: "prompt", pause: 500 },
  { text: "$ cd my_counter && indie lint", cls: "prompt" },
  { text: "lint ok: verilator clean: 1 file(s), 0 warning(s)  (0.2s, runs/lint/20261201-065853)", cls: "ok", pause: 500 },
  { text: "$ indie sim", cls: "prompt" },
  { text: "  PASS: tb_counter" },
  { text: "sim ok: PASS (vvp, 83 ms)  (0.2s, runs/sim/20261201-065853)", cls: "ok", pause: 700 },
  { text: "", pause: 100 },
  { text: "$ cd ../gcd && indie flow --pdk-root /foss/pdks", cls: "prompt" },
  { text: "LibreLane 3.1.0.dev6: 80 steps -> runs/flow/20261201-065952", cls: "dim" },
  { text: "  ok     Yosys.Synthesis                        2.8s" },
  { text: "  ok     OpenROAD.CTS                          20.3s" },
  { text: "  ok     OpenROAD.DetailedRouting              48.9s" },
  { text: "  ok     Magic.StreamOut                       31.0s" },
  { text: "  ...", cls: "dim" },
  { text: "  warn   Checker.MaxSlewViolations              0.0s", cls: "warn" },
  { text: "  area         3427 um2" },
  { text: "  setup slack  3.370 ns" },
  { text: "  router DRC   0" },
  { text: "flow ok: flow complete  (221.3s, runs/flow/20261201-065952)", cls: "ok", pause: 700 },
  { text: "", pause: 100 },
  { text: "$ indie signoff", cls: "prompt" },
  { text: "signoff of runs/flow/20261201-065952 on sky130A (Fab)", cls: "dim" },
  { text: "pass    DRC (magic)                  magic DRC clean", cls: "ok" },
  { text: "pass    LVS                          layout matches schematic (396 devices, 426 nets)", cls: "ok" },
  { text: "  ... (nine timing corners, all pass)", cls: "dim" },
  { text: "FAIL    max slew/cap/fanout          48 max slew, 0 max cap, 0 max fanout violations", cls: "bad" },
  { text: "NOT READY", cls: "bad" },
  { text: "  note: the shuttle precheck has not run: this is not yet a verified shuttle submission", cls: "dim" },
];

export const stages = [
  { n: 1, name: "Design", icon: "PenLine", gets: "Write and organise RTL: files, an editor with a language server, hierarchy, live lint markers, and the clock and PDK in indie.toml.", gate: "indie lint reports no errors." },
  { n: 2, name: "Verify", icon: "FlaskConical", gets: "Lint, simulation (Icarus or Verilator), cocotb tests, waveforms, coverage, formal proofs with SymbiYosys, gate-level simulation.", gate: "The testbench prints PASS and the formal proofs hold." },
  { n: 3, name: "Synthesize", icon: "Cpu", gets: "Yosys synthesis, a schematic viewer, cell and area statistics, pre-layout timing, and the PDK manager.", gate: "Synthesis succeeds and indie equiv shows the netlist matches the RTL." },
  { n: 4, name: "Implement", icon: "Layers", gets: "RTL to layout with LibreLane or OpenROAD-flow-scripts: a flow graph, a config editor, a KLayout layout viewer and run history.", gate: "The flow's own checks pass: DRC, LVS, setup and hold timing." },
  { n: 5, name: "Analyze", icon: "LineChart", gets: "Timing per corner, power, area, a signoff dashboard, reports, run diff, and a shuttle package for Fab PDKs.", gate: "indie signoff --require-ready exits 1 unless the run is clean on a Fab PDK." },
] as const;

export const features = [
  { icon: "FileCog", title: "One project file", body: "indie.toml holds sources, PDK, clock and flow settings. indie setup installs one pinned OSS CAD Suite release and checks its SHA-256." },
  { icon: "MonitorCog", title: "Windows first", body: "Tools run natively, inside WSL2 or in Docker. indie doctor shows which tool was found on which backend." },
  { icon: "Crosshair", title: "Cross-probing", body: "Move between the editor, waveform, schematic and layout from a signal, a net or a violation." },
  { icon: "Workflow", title: "Flow graph and run history", body: "Every run is an immutable folder with its log and run.json. indie runs diff compares two runs." },
  { icon: "ShieldCheck", title: "Signoff and a hard gate", body: "A signoff dashboard over the reports. There is no flag that skips the gate, and Learning PDKs are never marked ready." },
  { icon: "Bot", title: "An assistant on a leash", body: "21 allowlisted tools, no shell, no path outside the project, and every file write is a proposal you approve. Use Claude or another cloud model with your own key, or a local model that runs on your machine." },
  { icon: "Plug", title: "MCP server", body: "indie mcp serves the same tools to Claude Code and other MCP clients, under the same limits." },
  { icon: "Terminal", title: "Everything is a command", body: "Each operation is a CLI command with --json. The desktop app calls the same operations; it adds no logic of its own." },
] as const;

/** Wrapped tools, from README.md and the engine image. The count on the page is this list's length. */
export const tools = ["Icarus Verilog", "Verilator", "cocotb", "Yosys", "SymbiYosys", "EQY", "OpenROAD", "LibreLane", "OpenROAD-flow-scripts", "KLayout", "Magic", "Netgen", "Surfer"] as const;

/** Counted from the repo on 2026-12-08: site/src/reference/cli.md (commands), site/src/concepts/agent-security.md (agent tools),
 *  site/src/concepts/pdk-classes.md (PDKs). */
export const facts = [
  { value: 5, label: "workflow stages" },
  { value: 36, label: "CLI commands, all with --json" },
  { value: tools.length, label: "open tools wrapped" },
  { value: 21, label: "allowlisted agent tools" },
  { value: 8, label: "PDKs in the catalogue" },
] as const;

/** Screenshots of the real desktop app (docs/status/W10-site-shots.md). `caption` says what was run; only Analyze shows a stored run. */
export const shots = [
  { id: "home", label: "Home", file: "home", alt: "The Home tab with the my_counter project open: quick start tiles, the recent designs table and the five stage pills, Design, Verify and Synthesize passing.", caption: "A project made from the counter template. The Design, Verify and Synthesize stages passed in this session." },
  { id: "design", label: "Design", file: "design", alt: "The Design stage: the file explorer, counter.v open in the code editor, and the Runs panel listing a passed lint, simulation and synthesis.", caption: "The editor and the Runs panel. The three runs were started from the app a minute earlier: lint, Icarus Verilog and Yosys." },
  { id: "verify", label: "Verify", file: "verify", alt: "The Verify stage: the Tests list with the passing counter testbench, the Surfer waveform viewer showing the count, clk, en and rst signals, and the simulation log below.", caption: "A simulation run with Icarus Verilog, then the waveform in the built-in Surfer viewer." },
  { id: "synthesize", label: "Synthesize", file: "synthesize", alt: "The Synthesize stage: the last synthesis summary with 22 cells and the counter module, and the schematic of the counter drawn from the Yosys netlist.", caption: "Generic Yosys synthesis of the counter and the schematic drawn from its netlist." },
  { id: "analyze", label: "Analyze", file: "analyze", alt: "The signoff dashboard for a sky130A run: timing in nine corners, DRC, LVS, antenna, slew, IR drop and power all passing, and a shuttle precheck card marked not run.", caption: "Sample run: a LibreLane run of the open spm example on sky130A, done earlier and read by the app. The shuttle precheck was not run, so this is not a verified submission." },
  { id: "assistant", label: "Assistant", file: "assistant", alt: "The assistant model manager: the answering model, the local Ollama status, and the model list with size, licence and an Installed or Download button for each.", caption: "The model manager reading the local Ollama on the capture machine. Nothing was downloaded or changed." },
  { id: "palette", label: "Command palette", file: "palette", alt: "The command palette listing New project, Open project folder, Lint, Simulate, Synthesize and Toggle light or dark theme.", caption: "The command palette over the Design stage." },
] as const;

/** From crates/indie-pdk/src/pdks.toml (the catalogue the app ships), checked 2026-12-02. `cls` is the PDK class from
 *  site/src/concepts/pdk-classes.md; Learning PDKs are never marked manufacturable (rule 5). */
export const pdks = [
  { name: "sky130A", title: "SkyWater SKY130", node: "130 nm", cls: "Fab", flow: "LibreLane" },
  { name: "gf180mcuD", title: "GlobalFoundries GF180MCU (D)", node: "180 nm", cls: "Fab", flow: "LibreLane" },
  { name: "ihp-sg13g2", title: "IHP SG13G2 SiGe BiCMOS", node: "130 nm", cls: "Fab", flow: "LibreLane" },
  { name: "icsprout55", title: "ICsprout 55 nm", node: "55 nm", cls: "Fab, experimental", flow: "LibreLane" },
  { name: "nangate45", title: "FreePDK45 / Nangate Open Cell Library", node: "45 nm", cls: "Learning", flow: "OpenROAD-flow-scripts" },
  { name: "osu025", title: "OSU 0.25 um standard cells", node: "250 nm", cls: "Learning", flow: "OpenROAD-flow-scripts" },
  { name: "asap7", title: "ASAP7 (predictive)", node: "7 nm", cls: "Learning", flow: "OpenROAD-flow-scripts" },
  { name: "gt2n", title: "GT2N (predictive nanosheet)", node: "2 nm", cls: "Learning", flow: "OpenROAD-flow-scripts" },
] as const;

/** The guided local-assistant setup, from site/src/local-assistant.md and docs/status/Q1-model-manager.md. */
export const localAiSteps = [
  { title: "The app checks what you have", body: "It looks for Ollama and for models you already have, and tells you the next step in plain words." },
  { title: "You choose a model", body: "It suggests a size from your RAM and graphics memory, and shows each model's licence and download size." },
  { title: "You start the download", body: "Nothing is downloaded until you accept the licence and click. It checks free disk space first, shows progress, and you can cancel and resume." },
  { title: "Ask, or let it build", body: "Chat about the app and your project, with sources for every answer. The autopilot can draft a small block and run the checks, and you approve every file it writes." },
] as const;

export const faq = [
  { q: "Who is it for?", a: "Anyone who wants to design a chip: students, makers, FPGA hobbyists, curious software developers, researchers and small teams. You need no licence, no account and no chip-design background to start. If you know a little programming, the desktop app, the tutorials and the AI assistant take you from a first simulation to a layout. \"For everyone\" is about access, not outcomes: it does not mean every design can be manufactured." },
  { q: "Is it really free?", a: "Yes. IndieSilicon is Apache-2.0 and everything the CLI does is free. There is no paid tier on this page and no account. The tools it drives have their own licences and run as separate programs." },
  { q: "Does it work on Windows?", a: "Yes, and Windows is the first target. Simulation and synthesis run natively with the tools that indie setup installs. Place and route needs Linux tools, so it runs in WSL2 or Docker. indie doctor shows what was found. Only the Windows setup was tested end to end; the Linux and macOS tool bundles are pinned by hash but were not run." },
  { q: "Which PDKs can I tape out with?", a: "Only the Fab PDKs: sky130, gf180mcuD and ihp-sg13g2 (icsprout55 is experimental). Even there, a chip is ready only when indie signoff is clean and the shuttle precheck has passed. The Learning PDKs (asap7, nangate45, gt2n, osu025) are predictive, not manufacturable. You can run the full flow on them to learn, but the app shows no tapeout button for them and indie tapeout refuses them." },
  { q: "Does my design leave my machine?", a: "No, unless you turn the assistant on. The tools run locally. The assistant is opt-in: with Claude or another cloud model it sends your questions and the parts of the project it reads to the API using your own key. The desktop app has a strict content security policy and there is no telemetry. With a local model (run through Ollama) nothing leaves your machine at all." },
  { q: "What tools does it wrap?", a: "Icarus Verilog, Verilator, cocotb, Yosys, SymbiYosys, EQY, OpenROAD, LibreLane, OpenROAD-flow-scripts, KLayout, Magic, Netgen and the Surfer waveform viewer. It does not reimplement any of them. The value is the integration: one project file, pinned versions, Windows support, one diagnostic format, and the agent layer." },
  { q: "Can I use it in CI?", a: "Yes. The repository has a composite GitHub Action that builds indie from source, installs tools and runs commands such as lint, sim and synth with --json, then annotates the pull request. Every command exits 0, 1 (the design failed) or 2 (could not run), so any CI system can use it." },
  { q: "Is the Windows installer signed?", a: "No. Windows shows \"unknown publisher\" in SmartScreen because the build has no code-signing certificate. You can choose More info, then Run anyway. If you want to check the file, \"Verify your download\" shows how." },
  { q: "Do I need to download the AI model separately?", a: "Yes, and it is your choice. No model is bundled in the installer. The app guides you: it finds Ollama, suggests a model that fits your machine, shows the licence, and starts the download only when you click. Some models are non-commercial only (for example the 3B Qwen coder), and the app labels that." },
  { q: "What can it not do?", a: "Small local models make many mistakes when they write RTL, so treat their output as a draft and read what you approve. The open PDKs are 130 nm and 180 nm class, so this is not a route to advanced nodes. There is no UVM and no full SVA support. It does not replace a commercial EDA suite." },
] as const;
