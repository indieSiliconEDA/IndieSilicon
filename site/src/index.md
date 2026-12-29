# IndieSilicon

**Chip design for everyone.** IndieSilicon is for anyone who wants to design a chip. You do not
need a licence, an account or a chip-design background to start.

IndieSilicon is a tool for designing small chips with open-source software. You write
Verilog or SystemVerilog. IndieSilicon runs the open tools that simulate it, turn it into
gates, place and route it, and check the layout. You can do all of it from one command-line
program, `indie`, from a desktop app, from CI, or by asking an AI agent.

It does not replace those tools. It runs Icarus Verilog, Verilator, Yosys, SymbiYosys,
OpenROAD (through LibreLane or OpenROAD-flow-scripts), KLayout, Magic and Netgen for you,
reads their output, and keeps every run in a folder you can look at.

## Where to start

- New here? Read [Getting started](getting-started.md), then do the
  [first simulation](tutorials/01-first-simulation.md). It takes about ten minutes.
- Want a layout? Do the [first GDS](tutorials/03-first-gds.md). You need Docker and a
  PDK, and the run takes a few minutes.
- Want to try physical-design settings? Use [IndieHarness](indieharness.md) to run
  bounded trials, compare verification and layout results, and review your chosen change.
- Want to know what is real and what is not? Read
  [What open tools can and can't do](tools.md) and the "Not verified" notes in each tutorial.

## What this documentation promises

- Every command in the tutorials was run on a fresh project before it was written down.
  The output excerpts come from those runs. Paths are shortened to `<project>`.
- Where a step could not be run (it needed a download that was too big, or an API key),
  the page says so next to the step. It does not describe an untested step as if it worked.
- IndieSilicon is early software. Many parts are built and tested against recorded tool
  output but have had only one or two real runs. Known problems are listed in the
  repository's issue tracker.

## What IndieSilicon will not claim

A layout that passes the checks on a **Learning** PDK (ASAP7, Nangate45, GT2N, OSU025) can
never be built into a chip. Those PDKs are predictive or educational. IndieSilicon shows
"Predictive PDK, not manufacturable" for them and has no tapeout command for them.

Even on a PDK that can be manufactured, a clean report from these tools is not a promise
that a foundry or shuttle will accept the design. The shuttle's own check decides. See
[PDK classes](concepts/pdk-classes.md).
