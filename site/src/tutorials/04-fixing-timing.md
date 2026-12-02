# 4. Fixing timing

**Goal:** make a flow fail on purpose with a clock that is too fast, read the explanation
`indie` gives, change the configuration, and run again.
**Time:** two flow runs of about 3 minutes each. **Needs:** the setup from [tutorial 3](03-first-gds.md).

**Verified:** steps 1 to 6 were run on 2026-12-01 with the same setup as tutorial 3 (LibreLane
3.1.0.dev6, sky130A, Docker). **Not verified:** the AI agent step (step 7). It needs an Anthropic API
key and the authors have not used one with IndieSilicon. The page says what is checked and what is not.

## What "timing" means here

A chip is a set of flip-flops joined by logic. On every clock tick, a signal must get from one
flip-flop through the logic to the next one before the next tick. The time you have is the clock
**period**. If the logic is slower than the period, the chip is wrong. That is a **setup
violation**. The tools measure it as **slack**: period minus path delay. Positive slack is good,
negative slack is a violation. A **hold violation** is the opposite: data that arrives too soon.

## 1. Make a design with an impossible clock

```sh
cp -r examples/golden/gcd gcd_fast
cd gcd_fast
```

In `indie.toml`, change the clock period in `[constraints]` from 10 ns to 0.2 ns. That is a 5 GHz clock,
far beyond what sky130 can do:

```toml
[constraints]
clock_port = "clk"
clock_period_ns = 0.2
```

## 2. Run the flow and watch it fail

```sh
indie flow --pdk-root /foss/pdks
```

(Use the same `INDIE_DOCKER_IMAGE` and Git Bash note as in tutorial 3.) The run takes about three
minutes and does **not** stop at the first problem. The timing checks are at the end, and the
flow keeps going so that you get a layout to look at.

```text
  ok     Netgen.LVS                             1.2s
  ok     Checker.LVS                            0.0s
  FAIL   Checker.SetupViolations                0.0s
  FAIL   Checker.HoldViolations                 0.0s
  warn   Checker.MaxSlewViolations              0.0s
  ok     Checker.MaxCapViolations               0.0s
  ok     Misc.ReportManufacturability           0.0s

Checker.SetupViolations failed:
  Setup violations found in the following corners:
  * max_ff_n40C_1v95
  * max_ss_100C_1v60
  ...
  * nom_tt_025C_1v80 (a deferred error: the flow continues, the run fails at the end)
```

## 3. Read the explanation

After the failed step, `indie flow` looks the failure up in a built-in list of known causes
(41 entries) and prints it:

```text
Likely cause: The design is too slow for the clock (setup violations)
  At least one timing corner cannot meet the clock period: a signal path takes longer than one cycle. The flow runs to the end and then fails (Checker.SetupViolations), so a layout exists but it is too slow.
  Log: Setup violations found in the following corners:
  Try clock_period_ns: Raise the period (a slower clock). The worst setup slack in the metrics shows by how much. (The path delay is fixed by the logic and the PDK; the period is the budget.)
  Try FP_CORE_UTIL: Lower it a little (for example by 10). (Shorter wires on a roomier die can recover some slack.)
  Try: Pipeline the longest path in the RTL if the period must stay. (Fewer gates between registers means a shorter path.)
Likely cause: Maximum slew or capacitance violations
  ...
Note: The timing repair could not fix every violation
  ...
  Log: [RSZ-0062] Unable to repair all setup violations.
  Try clock_period_ns: Relax the clock until the worst slack is not negative. (The repair cannot beat the logic depth.)

  area         4265 um2
  utilisation  63.1 %
  setup slack  -5.848 ns
  hold slack   -0.381 ns
  ...
flow FAILED: 2 checks failed (first: Checker.SetupViolations)  (170.9s, runs/flow/20261201-070359)
```

How to read this:

- **Likely cause** is a guess from the log text. It matches known messages. It can be wrong, and a
  failure that is not in the list gets no explanation. Always check against the numbers.
- **Try** lines name a setting and a direction. `clock_period_ns` is in `[constraints]`.
  `FP_CORE_UTIL` is a flow variable in `[flow.config]`.
- **setup slack -5.848 ns** is the number that matters. The slowest path takes about 6 ns longer than
  0.2 ns allows. So the design needs a period of at least roughly 6 ns in the slowest corner. The
  fix is to ask for less, not to tune.

`indie status` shows where it hurts, and `indie signoff` lists every corner:

```text
implement   ok       flow finished
analyze     fail     timing (STA) failed; max slew/cap/fanout failed
```


```text
FAIL    timing (STA) (max_ss_100C_1v60)   setup violated: worst slack -5.848 ns, TNS -217.068 ns, 53 endpoints; hold violated: ...
```

## 4. Find the setting: `indie flow vars`

The flow has 373 settings (variables). You do not have to know them by heart:

```sh
indie flow vars --filter CORE_UTIL
```

```text
2 variables (Classic flow)
  FP_CORE_UTIL                       Floorplan    default 50         from OpenROAD.Floorplan number
  PL_TARGET_DENSITY_PCT              Placement    default -          from OpenROAD.GlobalPlacementSkipIO number
```

Each line has the name, the stage, the default, the step that reads it and the type. `--check` checks
`[flow.config]` against the types, `--set NAME=VALUE` sets a value (comments in your `indie.toml`
are kept) and `--unset NAME` removes it. `indie flow vars` also prints which step you must rerun from:

```sh
indie flow vars --set FP_CORE_UTIL=35
```

```text
indie.toml updated. Rerun with `indie flow --from OpenROAD.Floorplan` (68 of 80 steps)
```

The step it names is the first one that reads that variable, so everything before it can be
reused. A wrong type is refused and nothing is written:

```text
error: FP_CORE_UTIL: expected a number, got a string
indie.toml was not changed
```

The clock period is not a flow variable. It lives in `[constraints]`, so you edit it by hand.

## 5. Change the configuration and rerun

The explanation said to raise the period. From the slack we know that about 6 to 7 ns is the limit
here. Take 8 ns, which leaves some room:

```toml
[constraints]
clock_port = "clk"
clock_period_ns = 8.0
```

```sh
indie flow --pdk-root /foss/pdks
```

A new clock period feeds synthesis, so a full run is the safe choice (no `--from`):

```text
  area         3427 um2
  utilisation  50.7 %
  setup slack  1.370 ns
  hold slack   0.130 ns
  wirelength   8248 um
  router DRC   0
  power        0.971 mW
  ...
flow ok: flow complete  (164.5s, runs/flow/20261201-070714)
```

Compare the two runs:

```sh
indie runs diff flow/latest~1 flow/latest
```

```text
a: flow/20261201-070359  failed      2 checks failed (first: Checker.SetupViolations)
b: flow/20261201-070714  ok          flow complete
status: failed -> ok

METRIC                                      A              B  CHANGE
area_um2                          4265.34 um2    3427.04 um2  -838.3 (-19.7%) better
wns_ns                              -5.848 ns      1.3698 ns  +7.2177 (+123.4%) better
whs_ns                             -0.3812 ns      0.1298 ns  +0.511 (+134.0%) better
power_mw                           48.4781 mW      0.9708 mW  -47.5073 (-98.0%) better
extra.timing__setup_vio__count            477              0  -477 (-100.0%) changed
extra.timing__hold_vio__count             269              0  -269 (-100.0%) changed
...
Generated config differences:
  01-verilator-lint/config.json (changed, +1 -1)
    -    "CLOCK_PERIOD": 0.2,
    +    "CLOCK_PERIOD": 8,
```

(The full output also lists the config difference of every step: pipe it to `head`.) Timing is
met. The layout came out smaller, because the tools no longer burned area on a hopeless repair.

**Is this design ready now?** No. `indie signoff` on the new run still says NOT READY, for the same
reason as in tutorial 3: 48 max-slew violations in the slowest corner, and no shuttle precheck. Timing is
fixed; slew is a different problem.

## 6. Rerunning part of the flow

When the change affects only later steps, you can skip the early ones. Tutorial 3's design still
has the slew violations. The slew explanation suggested `GRT_DESIGN_REPAIR_MAX_SLEW_PCT`. That variable is
read by the step `OpenROAD.RepairDesignPostGRT`, which is **off by default**. So the experiment was:

```sh
indie flow vars --set RUN_POST_GRT_DESIGN_REPAIR=true
indie flow vars --set GRT_DESIGN_REPAIR_MAX_SLEW_PCT=40
indie flow --pdk-root /foss/pdks --from OpenROAD.RepairDesignPostGRT --resume-from <full run folder>
```

`--from` reuses the results of all earlier steps from `--resume-from` (default: the latest run). It
took 2 minutes 37 seconds instead of 3 minutes 41. The result: max-slew violations went from 48 to
37 over all corners. That is **not** a fix.
IndieSilicon still says NOT READY, and the authors did not find a setting that clears it.

Two things to know:

- `OpenROAD.RepairDesignPostGRT` does not appear in the step list of the default full run, and
  `RUN_POST_GRT_DESIGN_REPAIR` defaults to false. So `GRT_DESIGN_REPAIR_MAX_SLEW_PCT` alone should
  change nothing. The explanation now names both variables. (We inferred this; we did not run that
  exact case.) We did run the step on with the default percentage: it ran for 4.2 s and gave exactly the
  same numbers as before.
- If the latest run was itself a partial `--from` run, the next `--from` fails with "the earlier run has
  no results for any step before ...". Point `--resume-from` at the last **full** run. A relative path such as `runs/flow/<time>` is
  taken relative to the project folder.

## 7. Asking the AI agent (not verified)

> **Not verified.** The authors have no API key for this project and did not call the model. Nothing
> here shows what the model says. What was verified is the part around it, below.

The agent has the same information you have, through a fixed set of tools. For this problem it would
use `list_flow_steps` and `read_step_log` (the tail of a step's log, with the known causes added),
`compare_runs`, and `propose_config_change`. That last tool returns a **diff** of `indie.toml`
checked against the flow's variable list. It does not write the file.

To try it yourself:

```sh
indie auth login                       # reads the key from stdin, stores it in the OS keychain
indie ask "why did my flow fail, and what should I change?"
```

You would see each tool call as it happens. If the agent proposes a change, you get a diff and
`Apply? [y/N]`. There is no `--yes` flag. Applying it is your decision.

What **was** verified, without a key:

```sh
indie auth status
indie ask --dry-run "why did my flow fail?"
```

```text
API key: not configured. Run `indie auth login` or set ANTHROPIC_API_KEY.
```

`--dry-run` printed the exact request (about 30 KB of JSON): the question, the system prompt, the 21
tool definitions, and `"x-api-key": "<redacted>"`. It sent nothing.

The tool layer itself was tested with a **scripted agent** (a fixed list of tool calls, no model).
It is the ignored test `impossible_clock_is_fixed_by_the_agent_tools` in `indie-core`:

```sh
INDIE_DOCKER_IMAGE=indie-iic:local INDIE_FLOW_PDK_ROOT=/foss/pdks \
  INDIE_FLOW_TEST_DIR=<a folder on a big drive> \
  cargo test -p indie-core impossible_clock -- --ignored --nocapture
```

It makes the `spm` design too fast (0.2 ns), calls `run_flow` (fails with a known cause for
setup violations), calls `propose_config_change` with a 10 ns clock, applies the diff as a user would,
calls `run_flow` again (passes), and calls `compare_runs`.

### The scripted-agent run

The authors ran this test for this tutorial on 2026-12-01. It passed in 355 seconds. What the tool layer returned:

```text
flow FAILED: 2 checks failed (first: Checker.SetupViolations) (206 s, ...)
metrics: setup slack -1.903 ns, hold slack -1.013 ns, area 4345.420 um2, utilisation 65.038 %, router DRC 0
failed step: Checker.SetupViolations (read it with read_step_log)
  ... the same "Likely cause" and "Try clock_period_ns" text as in step 3 ...
flow ok: flow complete (144 s, ...)
metrics: setup slack 4.693 ns, hold slack 0.104 ns, area 4722.030 um2, utilisation 70.674 %, router DRC 0
```

That shows that the tools an agent gets can find, explain and fix this failure. It shows nothing about
how well a real model would choose among them.

## What you learned

- A failing flow still produces a layout. Read `setup slack` first: negative means too slow.
- "Likely cause" and "Try" lines help, but they are a lookup, not a diagnosis. One of them named a
  setting that does nothing unless another is on.
- `indie flow vars` finds settings. `--from` skips finished steps. `indie runs diff` shows what changed.
- Fixing one check can leave another failing.
