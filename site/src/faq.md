# FAQ

## Who is IndieSilicon for?

Anyone who wants to design a chip: students, makers, FPGA hobbyists, software developers who are
curious, researchers and small teams. You do not need a chip-design background. If you know a
little programming, the desktop app and the [tutorials](tutorials/01-first-simulation.md) take you
from a first simulation to a layout, and the AI assistant can explain each step. "For everyone"
is about access: it costs nothing and runs on a laptop. It does not mean every design can be
manufactured. See "What is a PDK, and which one should I pick?" below.

## Do I need to pay for anything?

No for IndieSilicon and the tools it runs: they are open source. The AI assistant is optional. With
a local model (through Ollama) it is free and nothing leaves your computer; with Claude or another
cloud model you use your own API key, and the provider charges for use.
A real chip on a shuttle costs money. See the shuttle's own page for prices.

## Does it work on Windows? On macOS?

The front end (lint, simulate, synthesize, formal) runs natively on Windows, Linux and macOS
through the OSS CAD Suite. The back end (place and route, signoff) needs Linux, so on Windows it
runs in WSL2 (the app's **Set up everything** installs IndieSilicon's own engine there) or Docker,
and on macOS in Docker. The authors developed and tested on Windows 11. The
Linux and macOS paths were not run.

## What is the difference between `indie sim` and `indie synth`?

`indie sim` runs your testbench on your RTL, to see whether the design behaves. `indie synth` turns
your RTL into gates and reports how many. They check different things. Equivalence checking
(`indie equiv`) then asks whether the gates still do what the RTL does.

## `indie doctor` says a tool is `not found`. Now what?

Install it, or use another backend. See [Getting started](getting-started.md) and
[Backends](concepts/backends.md). `indie doctor` shows which backend each tool uses.

## Why does `indie` not use Docker by itself?

There is no default image on purpose: tool versions must be pinned, and "latest" is not a version.
Set `INDIE_DOCKER_IMAGE` or `[backends.docker] image`.

## What is a PDK, and which one should I pick?

A PDK is the data for one manufacturing process. To make a real chip, pick a Fab PDK, such as
sky130A. To learn the flow on a modern node, pick a Learning PDK, such as ASAP7, and remember
that it can never be built. See [PDK classes](concepts/pdk-classes.md).

## My flow failed. How do I find out why?

`indie flow` prints the failed step, then "Likely cause" and "Try" lines for the common failures.
The full log of every step is in `runs/flow/<timestamp>/<NN-step>/`. See
[Fixing timing](tutorials/04-fixing-timing.md).

## `indie signoff` says NOT READY, but DRC and LVS are clean.

"Ready" needs every check to pass, including max slew, capacitance and fanout over all corners,
and the shuttle's own precheck. A check that did not run counts as not passed. The report names
the failing check. In [tutorial 3](tutorials/03-first-gds.md) the `gcd` design is DRC and LVS clean
and still not ready, because of slew violations.

## Can I tape out a design made with ASAP7?

No. There is no foundry process behind it. `indie tapeout` refuses it and there is no override.

## Do I need Docker on Windows?

No. WSL2 is enough: the engine runs as its own WSL2 distro. Docker is an alternative backend if you
already use it.

## Can the AI agent break my project?

It cannot run a shell or write a file on its own. Every change is a diff that you approve. It can
run your simulation and flow, which execute your own code and use CPU time, and that is
why you should only point it at projects you trust. See
[the agent and MCP security model](concepts/agent-security.md).

## Where are my results?

In `runs/<operation>/<timestamp>/`. `indie runs` lists them. See
[Runs and the run store](concepts/runs.md).

## Is there a way to use it from Claude Code or another agent?

Yes: `indie mcp` serves the same tools over the Model Context Protocol. See
[Using indie from an MCP client](mcp.md).

## How do I report a bug in these docs?

Open an issue in the repository. If a command in a tutorial does not do what the page says, include
the command, its output and the output of `indie doctor`.
