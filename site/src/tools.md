# What open tools can and can't do

IndieSilicon runs open-source tools. It does not make them better than they are. This page
says where they are strong and where they are weak, so you do not find out the hard way.

It is based on the project's roadmap. Check it against the tools' own release notes before you
rely on a detail: this field moves fast.

## Stage by stage

| Stage | Open tool | How mature | What is missing |
|---|---|---|---|
| Simulation | Verilator, Icarus Verilog, cocotb (Python testbenches) | Good | UVM support in Verilator is still in progress. No mixed-language simulation. |
| Waveform debug | Surfer, GTKWave | Partial | Viewing is solid. Source-linked debug (trace a driver, click from a waveform to a schematic) is mostly missing from the open tools. IndieSilicon adds some of it. |
| Synthesis | Yosys with ABC; yosys-slang for SystemVerilog | Production for open PDKs | Lower quality of results than commercial tools. yosys-slang is still incomplete. |
| Place and route | OpenROAD, through LibreLane or OpenROAD-flow-scripts | Production for 130 nm and 180 nm | Linux only (Windows through WSL or Docker). Advanced nodes exist only as predictive PDKs. |
| Timing signoff | OpenSTA with OpenRCX | Good | No signal-integrity or crosstalk analysis. Multi-corner parasitics need extra setup. |
| Power | OpenSTA `report_power`, OpenROAD PSM | Partial | Static IR drop only. No dynamic or vectorless IR drop. |
| Formal | SymbiYosys, EQY | Partial | Full concurrent SystemVerilog assertions need a commercial front end. The open path covers immediate assertions and the subset Yosys understands. |
| Physical verification | KLayout, Magic, Netgen | Production for open PDKs | DRC and LVS decks exist only for the open PDKs (sky130, gf180mcu, ihp-sg13g2). |

Not covered at all: design for test (scan, ATPG), and analog design (planned for later).

## What this means in practice

- **Small digital chips on 130 nm to 180 nm work.** That is what shuttles such as Tiny Tapeout
  take, and it is the target of IndieSilicon.
- **Expect worse area and speed than a commercial flow.** Open synthesis and placement leave
  performance on the table.
- **Big or fast designs are hard.** A design that needs a 2 GHz clock, or hard IP such as SRAM
  and PLLs, is outside what the open flow handles well.
- **"Clean" is a statement about one tool version.** DRC, LVS and timing reports are only as
  good as the rule decks and models behind them.
- **The Linux back end needs real memory.** A small design like `spm` peaked at about 1 GiB in one measurement, and a larger one
  (`aes` on ASAP7) at 2.7 GiB. The GT2N 2 nm Learning PDK needs about 16 GB for small runs.
- **Windows is a second-class host for the back end.** Everything before place and route runs
  natively. OpenROAD, Magic, Netgen and LibreLane run in WSL2 or Docker, and WSL reading a Windows
  drive is slow.

## What IndieSilicon adds, and what it does not

IndieSilicon adds one project file, one command line, one error format, run records, a desktop
app, a CI action and an AI agent on top of those tools. It does not reimplement any of them. If a
tool has a bug or a limit, you have it too.

It does not claim commercial signoff, and it does not support manufacturing on predictive or
educational PDKs. See [PDK classes](concepts/pdk-classes.md).

## Things in IndieSilicon that are less finished than the tools

- The desktop app has been tested mostly with simulated backends. See [Desktop app guide](desktop-app.md).
- Only the sky130 flow (and one ASAP7 design) has had real runs. The gf180 and IHP flows,
  and the wafer.space and IHP shuttle packages, were not run against real tools.
- The AI agent has never been used with a real model by the authors of this documentation. Its
  tools are tested with a scripted agent.
- No installer or release download exists yet.
