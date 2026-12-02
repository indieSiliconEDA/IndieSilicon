# 2. First synthesis

**Goal:** turn the counter into gates, read the statistics, get a schematic netlist, and prove that
the gates do the same as the RTL.
**Time:** about 15 minutes. **Needs:** Yosys, and EQY for the last step. Tutorial 1 is a good
warm-up.

**Verified:** every command below was run on a fresh project, with the tools from the engine image
(Yosys 0.71, EQY) through the Docker backend:

```sh
export INDIE_DOCKER_IMAGE=indie-engine:local     # your engine image, see Getting started
```

Native Yosys (`indie setup`) works the same way, and the output is the same except for the first
line, which names the backend. Not verified: PDK-mapped synthesis (see the end of this page), and
drawing the schematic (that happens in the desktop app).

## 1. Start from the counter

```sh
indie new my_counter
cd my_counter
```

## 2. Synthesize

Synthesis turns RTL (`always @(posedge clk)`, `+`) into a netlist of simple gates and flip-flops.

```sh
indie synth
```

```text
$ [docker:indie-engine:local] /usr/local/bin/yosys -q -l runs/synth/20261201-065918/yosys.log -s runs/synth/20261201-065918/synth.ys

synth ok: 22 cells (6 types), 12 wires  (1.4s, runs/synth/20261201-065918)
  → runs/synth/20261201-065918/netlist.json
  → runs/synth/20261201-065918/netlist.v
```

This is generic synthesis: it maps to Yosys's built-in gate types, not to the cells of a real
process. That is enough to learn from and to compare designs. The script that ran is saved as
`synth.ys` in the run folder:

```text
read_verilog -sv "rtl/counter.v"
synth -top counter
tee -q -o "runs/synth/20261201-065918/stat.json" stat -json
write_json "runs/synth/20261201-065918/netlist.json"
write_verilog -noattr "runs/synth/20261201-065918/netlist.v"
```

## 3. Read the statistics

```sh
indie --json synth
```

The `metrics` field of the record holds the statistics:

```text
{'stats': {'cells': 22,
           'cells_by_type': {'$_AND_': 5, '$_NAND_': 1, '$_NOT_': 1, '$_SDFFE_PP0P_': 8,
                             '$_XNOR_': 1, '$_XOR_': 6},
           'wire_bits': 33, 'wires': 12}}
```

Reading it: eight flip-flops (`$_SDFFE_PP0P_`: a flip-flop with synchronous reset and enable, one
per bit of `count`) and 14 gates for the adder. If you change the design, run `indie synth`
again and use `indie runs diff synth/latest~1 synth/latest` to compare the two.

The netlist is plain Verilog in `runs/synth/<time>/netlist.v`:

```verilog
module counter(clk, rst, en, count);
  ...
  assign _06_[0] = ~count[0];
  assign _00_ = count[0] & count[1];
  ...
  always @(posedge clk)
    if (rst) count[0] <= 1'h0;
    else if (en) count[0] <= _06_[0];
```

## 4. Get the schematic

```sh
indie schematic
```

```text
$ [docker:indie-engine:local] /usr/local/bin/yosys -q -l runs/schematic/20261201-065938/yosys.log -s runs/schematic/20261201-065938/schematic.ys

schematic ok: 1 module(s), 4 cell(s)  (0.9s, runs/schematic/20261201-065938)
  → runs/schematic/20261201-065938/schematic.json
```

This is a separate, coarser Yosys run: it keeps the adder and the register as single boxes, so the
drawing is readable. The result is a netlist in Yosys JSON format (`schematic.json`).
**The CLI does not draw it.** The desktop app draws it (with netlistsvg) and opens the source line
of a cell when you click it. To draw it yourself, feed `schematic.json` to `netlistsvg`. Neither
drawing path was run for this tutorial.

## 5. Check equivalence

Synthesis can have bugs, and so can your understanding of what it did. EQY checks that the netlist
behaves like the RTL:

```sh
indie equiv
```

```text
$ [docker:indie-engine:local] /usr/local/bin/eqy -d /work/runs/equiv/20261201-065934/work -f /work/runs/equiv/20261201-065934/equiv.eqy
  EQY  ... run: Running strategy 'sby' on 'counter.count'..
  EQY  ... run: Proved equivalence of partition 'counter.count' using strategy 'sby'
  EQY  ... Successfully proved designs equivalent
  EQY  ... DONE (PASS, rc=0)

equiv ok: EQUIVALENT (1/1 partitions proven, strategy sby)  (2.6s, runs/equiv/20261201-065934)
```

(The `/work` paths are the project folder as the container sees it.)

`indie equiv` uses the newest synthesis run. If you changed the RTL after that run, it synthesizes
again first, so it never compares against a stale netlist.

On native Windows, EQY needs `make`, `bash`, `grep` and `awk` on your `PATH`. `indie doctor` tells you
if they are missing. In Docker and WSL they are there already.

### See it fail

To check that the check can fail, compare the RTL against a netlist of a different design. In
`counter.v` change `count + 1'b1` to `count + 2'd2`, run `indie synth`, copy the new
`netlist.v` to `bad_netlist.v`, restore the RTL, and add this to `indie.toml`:

```toml
[equiv]
gate = "bad_netlist.v"
```

```sh
indie equiv
```

```text
error[counter.count]: partition 'counter.count' is not equivalent between RTL and netlist (counterexample: runs/equiv/20261201-070558/work/strategies/counter.count/sby/counter.count/engine_0/trace.vcd)

equiv FAILED: NOT EQUIVALENT (1/1 partitions differ: counter.count)  (2.3s, runs/equiv/20261201-070558)
```

The exit status is 1, and the counterexample is a waveform you can open and look at. Remove the
`[equiv]` section again.

## Going further (not verified here)

- **Map to a real process.** Add `[pdk] name = "sky130A"` to `indie.toml`. `indie synth` then maps to
  the PDK's standard cells and reports area in square microns. It needs the PDK installed on the
  Linux side. This path was tested by the authors of that feature on their own machine, not for
  this tutorial.
- **Known gap:** `indie equiv` after a PDK-mapped synthesis does not work yet (EQY cannot find the
  cell models). Use generic synthesis for equivalence for now.
- **Timing before layout:** `indie sta` and `indie gls` time and simulate the mapped netlist. They
  also need a PDK.

## What you learned

- `indie synth` writes a netlist and statistics. `--json` gives you the numbers.
- `indie schematic` makes the data for a schematic. The app draws it.
- `indie equiv` proves the netlist matches the RTL, or shows you a counterexample.

**Next:** [First GDS](03-first-gds.md).
