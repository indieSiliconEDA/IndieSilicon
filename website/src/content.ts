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
  { n: 1, name: "Design", icon: "PenLine", gets: "Write RTL with an editor, a language server, live lint and the design hierarchy.", gate: "indie lint reports no errors." },
  { n: 2, name: "Verify", icon: "FlaskConical", gets: "Simulate with Icarus or Verilator, run cocotb tests, view waveforms, prove properties with SymbiYosys.", gate: "The testbench prints PASS and the proofs hold." },
  { n: 3, name: "Synthesize", icon: "Cpu", gets: "Yosys synthesis, a schematic viewer, cell and area statistics.", gate: "indie equiv shows the netlist matches the RTL." },
  { n: 4, name: "Implement", icon: "Layers", gets: "RTL to layout with LibreLane or OpenROAD-flow-scripts, viewed in KLayout.", gate: "DRC, LVS and timing pass." },
  { n: 5, name: "Analyze", icon: "LineChart", gets: "Timing per corner, power, area, signoff and a shuttle package.", gate: "indie signoff --require-ready passes on a Fab PDK." },
] as const;

export const features = [
  { icon: "FileCog", title: "One project file", body: "indie.toml holds sources, PDK, clock and flow settings. Tool versions are pinned." },
  { icon: "MonitorCog", title: "Windows first", body: "Tools run natively, in WSL2 or in Docker. indie doctor shows what was found." },
  { icon: "Crosshair", title: "Cross-probing", body: "Jump between code, waveform, schematic and layout." },
  { icon: "Workflow", title: "Run history", body: "Every run is kept with its log. Compare any two runs." },
  { icon: "ShieldCheck", title: "A signoff gate", body: "A signoff dashboard and a gate no flag can skip." },
  { icon: "Bot", title: "An assistant on a leash", body: "21 allowed tools, no shell, and you approve every file write. Claude, another cloud model, or a local one." },
  { icon: "Plug", title: "MCP server", body: "indie mcp gives the same tools to Claude Code and other MCP clients." },
  { icon: "Terminal", title: "Everything is a command", body: "Every operation is a CLI command with --json. The app uses the same ones." },
] as const;

/** Wrapped tools, from README.md and the engine image. The count on the page is this list's length.
 *  Order is the tool diagram's, clockwise from the top: the longest name sits at index 10 (the left side), where it has room. */
export const tools = ["Icarus Verilog", "Verilator", "cocotb", "SymbiYosys", "EQY", "Surfer", "Yosys", "OpenROAD", "LibreLane", "KLayout", "OpenROAD-flow-scripts", "Magic", "Netgen"] as const;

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
  { id: "design", label: "Design", file: "design", alt: "The Design stage: the file explorer, counter.v open in the code editor, and the Runs panel listing a passed lint, simulation and synthesis.", caption: "The editor and the Runs panel. The runs were started from the app a minute earlier: lint, Icarus Verilog, Yosys and the schematic." },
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
  { title: "It checks what you have", body: "It finds Ollama and the models you already have." },
  { title: "You choose a model", body: "It suggests a size for your RAM and GPU and shows the licence." },
  { title: "You start the download", body: "Nothing downloads until you click. You can pause and resume." },
  { title: "Ask, or let it build", body: "Chat with sources, or let the autopilot draft a block. You approve every file." },
] as const;

export const faq = [
  { q: "Who is it for?", a: "Anyone who wants to design a chip: students, makers, FPGA hobbyists, software developers, researchers and small teams. \"For everyone\" is about access, not outcomes: not every design can be manufactured." },
  { q: "Is it really free?", a: "Yes. It is Apache-2.0, with no paid tier and no account. The tools it drives keep their own licences." },
  { q: "Does it work on Windows?", a: "Yes, Windows comes first. Simulation and synthesis run natively; place and route runs in WSL2 or Docker." },
  { q: "Which PDKs can I tape out with?", a: "Only the Fab PDKs: sky130, gf180mcuD and ihp-sg13g2 (icsprout55 is experimental), and only once signoff is clean and the shuttle precheck has passed. Learning PDKs are for learning; tapeout is refused for them." },
  { q: "Does my design leave my machine?", a: "No. The tools run locally and there is no telemetry. Only a cloud AI model, if you turn one on, sees what it reads. A local model keeps everything on your machine." },
  { q: "Do I need to download the AI model separately?", a: "Yes, and only if you want one. The app finds Ollama, suggests a model that fits your machine, shows its licence and downloads it when you click." },
  { q: "Can I use it in CI?", a: "Yes. Every command has --json and clear exit codes, and the repository has a GitHub Action." },
] as const;
