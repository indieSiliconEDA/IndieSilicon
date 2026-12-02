# Tutorials

Five tutorials, in order. Each one was run on a fresh project, and the output excerpts come from
those runs. Where a step could not be run, the page says so.

| # | Tutorial | Time | Needs | How well verified |
|---|---|---|---|---|
| 1 | [First simulation](01-first-simulation.md) | 10 min | Icarus or Verilator | Fully run |
| 2 | [First synthesis](02-first-synthesis.md) | 15 min | Yosys, EQY | Fully run (generic synthesis) |
| 3 | [First GDS](03-first-gds.md) | 4 min run, plus setup | Docker, sky130 PDK | Fully run |
| 4 | [Fixing timing](04-fixing-timing.md) | 10 min run | Same as 3 | Run, except the AI agent step |
| 5 | [Submitting to Tiny Tapeout](05-tiny-tapeout.md) | | Same as 3, git | **Partly verified**: hardening, precheck and packaging not run |

The commands were run on Windows 11 in Git Bash. Output paths in the pages are shortened to
`<project>`. Times are from one machine and will differ on yours.

Tutorials 3 to 5 need a Linux toolchain with a PDK, which is the heaviest part of the setup.
Do tutorials 1 and 2 first even if layouts are your goal: they take the least setup.
