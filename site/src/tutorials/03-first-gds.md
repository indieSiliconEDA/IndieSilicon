# 3. First GDS

**Goal:** run a small design (`gcd`, a greatest-common-divisor unit of about 250 cells) from RTL
to a GDS layout file on the SkyWater sky130 process, then read the signoff report.
**Time:** about 4 minutes of running, plus setup. **Needs:** Docker, about 17 GB of disk for the
image, 4 GB of RAM for Docker, and a PDK.

**Verified:** this whole tutorial was run on Windows 11 with Docker Desktop (7.6 GiB for Docker),
LibreLane 3.1.0.dev6, on 2026-12-01. The flow took 3 minutes 41 seconds. The numbers below are from
that run, and they match the numbers the authors of the flow recorded in an earlier run of the
same design. Commands were run in Git Bash; PowerShell and cmd were not tried.

## 1. Set up the Linux side

Place and route needs Linux tools and a PDK. The verified setup uses the
[IIC-OSIC-TOOLS](https://github.com/iic-jku/IIC-OSIC-TOOLS) image, which contains the tools and the
sky130 PDK (under `/foss/pdks`). Its default entry point starts a desktop, which gets in the way, so
make a derived image in an empty folder (two lines, no new layers):

```text
# Dockerfile
FROM hpretl/iic-osic-tools@sha256:bc8a36ad88a3c9a8edf24cb4fa97141aaa570e1243be50b28eb90f980498e380
ENTRYPOINT []
```

```sh
docker build -t indie-iic:local .
export INDIE_DOCKER_IMAGE=indie-iic:local
```

The digest is the 2026.11 release that the authors tested. The first pull is about 4 GB
compressed and the image takes about 17 GB on disk. If you use a newer image, it may or may not
work: LibreLane and OpenROAD versions matter.

> **Not verified:** the other route, the engine image from `engine/` plus `indie pdk install
> sky130A --lean`. The engine image runs the flow tools (the authors ran them), but the PDK
> installer was never run end to end because the download is several GB.

In Git Bash on Windows, put `MSYS_NO_PATHCONV=1` before `indie flow` so that `/foss/pdks` is not
rewritten into a Windows path.

## 2. Get the design

`gcd` is one of the golden designs in the repository. Copy it so that you do not change the
original:

```sh
cp -r examples/golden/gcd gcd
cd gcd
cat indie.toml
```

```toml
[project]
name = "gcd"
top = "gcd"

[sources]
rtl = ["rtl/*.v"]

[sim]
simulator = "icarus"
testbench = ["tb/*.v"]
top = "gcd_tb"

[pdk]
name = "sky130A"
std_cell_lib = "sky130_fd_sc_hd"

[constraints]
clock_port = "clk"
clock_period_ns = 10.0

[flow]
engine = "librelane"

[flow.config]
FP_CORE_UTIL = 40
```

`[pdk]` picks the process. `[constraints]` is the clock: a 10 ns period is 100 MHz. `[flow.config]`
holds LibreLane variables, here a core utilisation of 40%.

## 3. Check the design works first

A broken design makes a slow, confusing layout run. Simulate it first:

```sh
indie sim
```

```text
  PASS
sim ok: PASS (vvp, 85 ms)  (0.2s, runs/sim/20261201-065949)
```

## 4. Look at the plan

```sh
indie flow --list-steps
```

```text
LibreLane 3.1.0.dev6, Classic flow (80 steps)
   1  Verilator.Lint                     optional  Verilator Lint
   2  Checker.LintTimingConstructs       optional  Lint Timing Error Checker
   ...
   6  Yosys.Synthesis                              Synthesis
  12  OpenROAD.STAPrePNR                           STA (Pre-PnR)
  13  OpenROAD.Floorplan                           Floorplan Init
```

That is the whole flow: lint, synthesis, floorplan, placement, clock tree, routing, fill,
streaming out the layout, DRC, LVS and the timing checks. Check that the machine has enough memory:

```sh
indie flow --check-ram --pdk-root /foss/pdks
```

```text
memory of docker:indie-iic:local: 7638 MiB
this flow needs about 2060 MiB, 4108 MiB recommended (...)
ok
```

(The excerpts show the image as `indie-iic:local`. The authors' run used an image with another
tag, built from the same digest with `ENTRYPOINT []`.)

## 5. Run the flow

```sh
indie flow --pdk-root /foss/pdks
```

`--pdk-root` points at PDKs that already exist inside the Linux side. (You can set the
`INDIE_FLOW_PDK_ROOT` environment variable instead.) Each finished step prints a line:

```text
LibreLane 3.1.0.dev6: 80 steps -> runs/flow/20261201-065952
  ok     Verilator.Lint                         1.8s
  ...
  ok     Yosys.Synthesis                        2.8s
  ...
  ok     OpenROAD.Floorplan                     1.7s
  ...
  ok     OpenROAD.CTS                          20.3s
  ...
  ok     OpenROAD.DetailedRouting              48.9s
  ...
  ok     Magic.StreamOut                       31.0s
  ok     KLayout.StreamOut                      1.3s
  ok     KLayout.Render                         0.7s
  ...
  ok     Netgen.LVS                             1.2s
  ok     Checker.LVS                            0.0s
  ok     Checker.SetupViolations                0.0s
  ok     Checker.HoldViolations                 0.0s
  warn   Checker.MaxSlewViolations              0.0s
  ok     Checker.MaxCapViolations               0.0s
  ok     Misc.ReportManufacturability           0.0s

  area         3427 um2
  utilisation  50.7 %
  setup slack  3.370 ns
  hold slack   0.130 ns
  wirelength   8248 um
  router DRC   0
  power        0.777 mW
  IR drop      0.430 mV
  gds          runs/flow/20261201-065952/58-klayout-streamout/gcd.klayout.gds
  metrics      runs/flow/20261201-065952/final/metrics.json

flow ok: flow complete  (221.3s, runs/flow/20261201-065952)
```

You can stop with Ctrl+C at any time. That cancels the run and kills the tools inside the container.

What the numbers say:

- **area**: the standard cells take 3427 square microns.
- **setup slack** +3.37 ns: the slowest path in the slowest corner finishes 3.37 ns before the 10 ns
  clock edge. Positive is good. **hold slack** is the same idea for data that arrives too early.
- **router DRC 0**: the router left no design-rule violations.
- `warn` on `Checker.MaxSlewViolations` means LibreLane found slow-switching signals but did not
  fail the flow. Remember this line for step 7.

Everything the run made is in `runs/flow/20261201-065952/`: a numbered folder for each step with its
log, `final/` with the results, `config.json` (the plain LibreLane config), and `reproduce.txt`
(how to run the same thing by hand).

## 6. The layout

The GDS file is `runs/flow/<time>/final/gds/gcd.gds` (about 1 MB). The flow also renders a picture of it:

![The routed gcd layout on sky130, rendered by KLayout](../images/gcd-layout.png)

To make a picture yourself with KLayout (no window opens):

```sh
indie layout thumbnail --out gcd.png --size 600x600 runs/flow/<time>/final/gds/gcd.gds
```

```text
wrote .\gcd.png (600x600, 5463 ms)
```

To open it in KLayout and look around, `indie layout open runs/flow/<time>/final/gds/gcd.gds`
(needs KLayout on your machine; the authors did not open the window for this tutorial).

## 7. Is it ready? Signoff

The flow's own checks passed. `indie signoff` judges the run again, from the reports, against a
stricter list:

```sh
indie signoff --report signoff.html
```

```text
signoff of <project>\runs\flow\20261201-065952 on sky130A (Fab)

pass    timing (STA) (max_ss_100C_1v60)               setup met: worst slack +3.370 ns; hold met: worst slack +0.911 ns
pass    timing (STA) (nom_tt_025C_1v80)               setup met: worst slack +6.290 ns; hold met: worst slack +0.349 ns
  ... (nine corners, all pass)
FAIL    max slew/cap/fanout                           48 max slew, 0 max cap, 0 max fanout violations over all corners (most in max_ss_100C_1v60)
pass    DRC (magic)                                   magic DRC clean
pass    DRC (klayout)                                 klayout DRC clean
pass    LVS                                           layout matches schematic (396 devices, 426 nets)
pass    antenna                                       no antenna violations
pass    IR drop                                       worst drop 0.459 mV (0.03%) on VGND
pass    power (nom_tt_025C_1v80)                      0.667 mW at nom_tt_025C_1v80 (...)
not run shuttle precheck                              the shuttle precheck is not run here: `indie tapeout` runs it (Fab PDKs only; Learning PDKs never get one)

NOT READY
  - max slew/cap/fanout failed: 48 max slew, 0 max cap, 0 max fanout violations over all corners (most in max_ss_100C_1v60)
  note: the shuttle precheck has not run: this is not yet a verified shuttle submission
```

The exit status is 1. **This is the honest result for this design:** the layout is DRC clean and
LVS clean, and timing is met in all nine corners, but 48 signals switch more slowly than the library
allows in the slowest corner. IndieSilicon counts that as a failure, and so would a shuttle precheck.
Also, no shuttle precheck was run, so even a clean report would say "not yet a verified shuttle
submission".

(The precheck line says it is not run here: it runs as part of `indie tapeout`, and only on Fab
PDKs. See [tutorial 5](05-tiny-tapeout.md).)

`--report signoff.html` wrote one self-contained HTML page with every check, the tool versions
when known, and the layout picture. Open it in a browser, or print it to PDF.

To fix the slew violations, you would change flow settings, for example with `indie flow vars`.
That is what [tutorial 4](04-fixing-timing.md) practises. Whether any particular setting fixes this
design's slew violations was **not tried** for this tutorial.

## What you learned

- `indie flow` runs the whole RTL-to-GDS flow and keeps every step's log.
- A passing flow is not the same as a ready chip. `indie signoff` applies a stricter gate.
- `gcd` on sky130 here is DRC and LVS clean with timing met, and still NOT READY.

**Next:** [Fixing timing](04-fixing-timing.md).
