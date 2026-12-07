# 1. First simulation

**Goal:** make a project, simulate it, look at the waveform, and see what a failure looks like.
**Time:** about 10 minutes. **Needs:** `indie` and Icarus Verilog or Verilator
([Getting started](../getting-started.md)). No Docker, no PDK.

**Verified:** every command below was run on a fresh project on Windows 11 with Icarus Verilog
14.0 (native) and Verilator 5.020 (in WSL). Output excerpts are real. Paths are shortened to
`<project>`.

## 1. Create the project

```sh
indie templates
```

```text
  counter    8-bit counter with a self-checking testbench
  blank_verilog empty Verilog top module
  blank      empty SystemVerilog top module
  counter_cocotb 8-bit counter with cocotb (Python) tests
  counter_formal counter with SymbiYosys formal properties (indie formal)
  tt_sky130  Tiny Tapeout project, SKY130 (indie tapeout tinytapeout)
  tt_ihp     Tiny Tapeout project, IHP SG13G2 (indie tapeout tinytapeout)
  tt_gf      Tiny Tapeout project, GF180MCU (indie tapeout tinytapeout)
```

```sh
indie new my_counter
cd my_counter
```

You now have:

```text
my_counter/
  indie.toml        the project file
  rtl/counter.v     the design: an 8-bit counter with reset and enable
  tb/tb_counter.v   the testbench: checks the count every cycle
  README.md
  .gitignore
```

Open `indie.toml`. The `[sim]` section says which simulator to use and which module is the
testbench top. See [The project file](../concepts/project-file.md).

## 2. Lint

Lint checks the code for mistakes without running it.

```sh
indie lint
```

```text
lint ok: verilator clean: 1 file(s), 0 warning(s)  (0.2s, runs/lint/20261201-065853)
```

If Verilator is not installed, `indie` uses Icarus for lint. The line before the result shows
which tool and backend ran (`[wsl:Ubuntu] ... verilator ...` here).

## 3. Simulate

```sh
indie sim
```

```text
$ [native] iverilog.exe -g2012 -o<project>\runs\sim\20261201-065853\sim.vvp -s tb_counter <project>\rtl\counter.v <project>\tb\tb_counter.v
$ [native] vvp.exe -n <project>\runs\sim\20261201-065853\sim.vvp
  VCD info: dumpfile waves.vcd opened for output.
  PASS: tb_counter
  <project>\tb\tb_counter.v:37: $finish called at 216000 (1ps)

sim ok: PASS (vvp, 83 ms)  (0.2s, runs/sim/20261201-065853)
  → runs/sim/20261201-065853/waves.vcd
```

`PASS` comes from the testbench: it prints `PASS: tb_counter` when it saw no error. `indie` reads
that line and sets the exit status to 0. The `$` lines show the exact commands that were run.

Everything from the run is in `runs/sim/20261201-065853/`: `log.txt`, `run.json` and `waves.vcd`.

## 4. Look at the waveform

`waves.vcd` is a standard waveform file. You can open it in any viewer (GTKWave, Surfer). The
desktop app embeds Surfer. From the command line, `indie wave` prints a table:

```sh
indie wave --list
```

```text
waves.vcd (VCD, timescale 1ps), 11 of 11 signal(s)
  tb_counter.count                         8[7:0]     wire
  tb_counter.clk                           1          reg
  tb_counter.en                            1          reg
  tb_counter.rst                           1          reg
  ...
  tb_counter.dut.count                     8[7:0]     reg
```

```sh
indie wave -s tb_counter.count --max-changes 6
```

```text
time  tb_counter.count
0     0bxxxxxxxx
5ns   0x00
15ns  0x01
25ns  0x02
35ns  0x03
45ns  0x04
[TRUNCATED: showing the first 6 rows, up to 45ns; tb_counter.count has 22 changes in the window. ...]
```

The count is unknown (`x`) until the reset at 5 ns. Then it counts up by one per clock.
`--from`, `--to` and `--radix` narrow the window and change the number format.

## 5. Break it on purpose

A tool is only useful if you understand what its failures look like. Open `rtl/counter.v` and
delete the `;` at the end of the line `count <= count + 1'b1;`. Then:

```sh
indie lint
```

```text
  %Error: .../rtl/counter.v:16:5: syntax error, unexpected end
     16 |     end
        |     ^~~
  %Error: Cannot continue

rtl/counter.v:16:5: error: syntax error, unexpected end

lint FAILED: verilator: 1 error(s), 0 warning(s)  (0.1s, runs/lint/20261201-065904)
```

The exit status is 1. The error points at the line **after** the mistake, which is where the
parser noticed it. Now run `indie sim` with the same mistake:

```text
  <project>\rtl\counter.v:16: syntax error
  <project>\tb\tb_counter.v:3: error: Malformed statement
  <project>\tb\tb_counter.v:4: warning: Static variable initialization requires explicit lifetime in this context.
  ...
sim FAILED: iverilog compile failed (19 problem(s))
```

One missing `;` produced 19 problems, most of them in the testbench file. Icarus loses track after
the first error. **Fix the first error and run again.** Put the `;` back.

Next, change a behaviour instead of the syntax. In `counter.v` replace `count + 1'b1` with
`count + 2'd2` and run `indie sim`:

```text
error: cycle 19: count=38, expected 19
error: cycle 20: count=40, expected 20
error: count changed while disabled (count=40)
error: FAIL: tb_counter (21 errors)

sim FAILED: FAIL (22 problem(s))  (0.1s, runs/sim/20261201-065905-2)
  → runs/sim/20261201-065905-2/waves.vcd
```

The design compiled but the testbench found it wrong. A failing design exits with status 1, and it
still writes a waveform, so you can see where it went wrong. Revert the change.

## 6. Machine-readable output

Every command takes `--json`:

```sh
indie --json sim
```

The record has `op`, `ok`, `summary`, `run_dir`, `commands` (the exact argument list of every tool),
`diagnostics`, `metrics` and `artifacts`. Scripts, CI and the AI agent read this.

```sh
indie runs
indie status
```

```text
RUN                                STATUS     STARTED              TIME  SUMMARY
lint/20261201-065853               ok         2026-12-01 06:58    237ms  verilator clean: 1 file(s), 0 warning(s)
sim/20261201-065853                ok         2026-12-01 06:58    231ms  PASS (vvp, 83 ms)
design      ok       1 source file; lint ok
verify      ok       lint ok; sim passed
synthesize  not run  not run yet
implement   not run  not run yet
analyze     not run  not run yet
```

## Use Verilator instead

Set `simulator = "verilator"` in `[sim]`. Verilator compiles your design to C++, so it needs a C++
compiler next to it. It was verified in WSL: the same testbench passes (`PASS (verilator, 174 ms)`,
about 5 s in total with the C++ build). **It writes no waveform here**: the run says
`$dumpvar ignored, as Verilated without --trace`. Use Icarus when you want `waves.vcd`.

## What you learned

- A project is `indie.toml` plus sources.
- `indie lint`, `indie sim` and `indie wave` give you the checks and the waveform.
- Every run is a folder under `runs/`.
- Exit status 1 is a design failure. Exit status 2 is "could not run".

**Next:** [First synthesis](02-first-synthesis.md).
