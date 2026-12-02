# ADR-015: How the shim drives LibreLane

Status: accepted (2026-11-27)

## Context
ADR-009 decided that LibreLane is wrapped through its Python API behind a small shim that runs
inside the Linux backend. ADR-013 fixed the interfaces (`Flow`, `FlowEvent`, `FlowMetrics`,
`LinuxWorkdir`) before any real output existed. This ADR records how the shim and
`LibreLaneFlow` actually work, based on a real LibreLane: 3.1.0.dev6 from the pinned
IIC-OSIC-TOOLS image (ADR-012), run on sky130A. The "what real output contradicted" section is
the list of ADR-013 statements that turned out wrong or incomplete.

## Decisions

### 1. Drive the Python API, never the CLI's output
`shim/indie_shim/librelane_runner.py` builds `librelane.flows.Classic` and calls `Flow.start`.
The flow graph, gating (`RUN_*` variables), `frm`/`to`/`skip` and the run directory layout all
stay LibreLane's. Nothing parses the console output. Two hooks give the per-step view:

- **`Step.start` is wrapped.** Every step, in every flow, goes through that one method
  (`SequentialFlow.run` calls `step.start(...)`). The wrapper sends `step_started`, calls the
  original, then sends `step_finished` with the state diff, or a failure. A step that is
  not started when the next one is, or when the flow ends, gets `step_finished: skipped` (gated
  off, `--skip`, before `from`, after `to`, after a failure). The step list itself comes from
  `Classic.Steps` and the gating table, so it needs no run.
- **A logging handler** on LibreLane's logger (`__librelane__`) replaces the rich console
  handlers. Tool output reaches it as `SUBPROCESS`-level records, LibreLane's own messages as
  `WARNING`/`ERROR`. Each record becomes a `step_log`; warnings and errors also become
  `diagnostic` events (tool lines like `[WARNING STA-1212] ...`, Yosys `Warning: ...` and
  Verilator `%Warning-X: file:line:col: ...` are parsed; at most 50 tool diagnostics per step).

The shim claims stdout for events: it duplicates fd 1 for itself and points fd 1 at stderr, so a
stray `print` or a child process cannot corrupt the JSON lines (rich writes its progress and
rule lines there too). The Rust side logs stderr to `log.txt` and keeps the last 30 lines for
failure messages.

### 2. One-way mapping of numbers: the shim sends raw metrics, Rust maps them
LibreLane's state carries its metrics under its own names (about 344 for a full sky130 run, many
per corner). The shim sends, with each `step_finished`, only what changed since the step before,
verbatim, under `metrics.extra`. `indie_flow::librelane::map_raw_metrics` applies
`LIBRELANE_METRICS` and picks a few signoff counts for `FlowMetrics::extra`. The table lives in
one place (Rust); Python knows no units. Non-finite numbers (`inf`) are sent as strings: JSON
has no `Infinity` and serde_json rejects it (LibreLane's own `metrics.json` writes a bare
`Infinity`).

### 3. "Run from step X" uses the state of the step before X, from an earlier run
`Flow.start(frm=X)` alone starts from the *last* `state_out.json` of a resumed run, that is, the
state after the whole earlier flow. That is wrong for "rerun CTS onward". `FlowRequest::resume_from`
therefore names an earlier run directory, and the shim loads `state_out.json` of the nearest
step before X that has a directory there (`NN-<slug>/`) and passes it as `with_initial_state`.
`frm` makes LibreLane skip the earlier steps. The new run directory holds only the steps that ran;
the state's file paths point into the earlier run, so that run must stay. An earlier run that
lacks the steps before X (it was itself a partial rerun) is a clear error that says to resume
from a run that has them. Proven with real runs (`from_cts_reruns_only_cts_onward_with_the_changed_variable`): after a run
`--to OpenROAD.ResizerTimingPostCTS`, a changed CTS variable and `--from cts --to OpenROAD.STAMidPNR-2`
started exactly `OpenROAD.CTS`, `OpenROAD.STAMidPNR-1`, `OpenROAD.ResizerTimingPostCTS`,
`OpenROAD.STAMidPNR-2`, the new value is in `01-openroad-cts/config.json`, and the new run
directory has no synthesis directory.

### 4. The run directory is ours; LibreLane writes into it
Rust creates `runs/flow/<timestamp>/` (ADR-007) and the shim passes it to LibreLane as the tag
`flow/<timestamp>` below `design_dir/runs/`, which is public API (`_force_run_dir` is the
private alternative). The inputs stay there for reproduction (ADR-003): `config.json` (a plain
LibreLane config: `meta.version 2`, `DESIGN_NAME`, `VERILOG_FILES` as Linux paths, `CLOCK_PORT`,
`CLOCK_PERIOD`, then the `[flow.config]` passthrough, which wins), `request.json`,
`reproduce.txt` (the `librelane --manual-pdk ...` command for the same config) and a copy of the
exact shim that ran (`shim/`).

### 5. How the shim is started
`env PDK_ROOT=<root> python3 <run dir>/shim/run_librelane.py --request <run dir>/request.json`,
an argument vector, in the backend where `librelane` resolves (`[backends] librelane` pins it;
`auto` is native Linux, then WSL, then Docker). Cancellation is the existing one: kill the
process tree (Docker: `docker kill` through 9A's cleanup).

- A plain `docker run <image> python3 ...` or `wsl -e python3 ...` has no login shell, so PATH
  lacks the EDA tools. `indie_shim/env.py` mirrors `engine/env.sh` (tool directories under
  `$TOOLS`, `openroad-librelane` first, `_LLN_OVERRIDE_OPENROAD`, the Python and library paths).
  It is idempotent, so it also works behind the engine image's own launchers.
- The PDK comes from the request (`PdkPaths::root`), never from the environment, and is given
  to LibreLane as `pdk_root=`. The Python API does not run ciel, so this is the equivalent of
  `--manual-pdk` (which IIC's own `librelane` wrapper passes).
- `--pdk-root DIR` on `indie flow` points at PDKs that are already installed in the backend
  (the IIC image has sky130A under `/foss/pdks`); without it the flow asks
  `PdkManager::paths` (ADR-014).
- IIC's image has an `ENTRYPOINT` that swallows arguments. 9A needs none, so a test image
  `FROM` the pinned base with `ENTRYPOINT []` was used; the engine image (9B) has none.

### 6. Composite steps are one step
`OpenROAD.RepairAntennas` is a `CompositeStep` that runs `OpenROAD.DiodeInsertion` and
`OpenROAD.CheckAntennas` through `Step.start`. They are not in `Classic.Steps`. The wrapper
passes calls through unreported while a flow step is open, so the event stream stays "one step
open at a time" and every id in the step list finishes exactly once. Their metrics and design
formats appear on the composite.

### 7. Step states and failures
- `ok` / `warn` / `fail` / `skipped` as in ADR-013. `warn` is set only by LibreLane's own
  warnings (for example "PNR_SDC_FILE is not defined"). A warning a tool printed and LibreLane
  re-logged as `[STA-1171] ...` stays a diagnostic but does not make the step `warn`: on sky130
  the unused IO libraries produce hundreds of those and every OpenROAD step would be yellow.
- A failing step sends one `diagnostic` (severity error, `code` = the step id) whose message
  is LibreLane's error plus the last 40 lines of a log, `file` = that log, and an `artifact` of
  kind `log`. The log is the step's own `<step>.log`; checker steps start no process and have none,
  so the run's `error.log` (then `flow.log`) is quoted instead (found with a clock period of
  0.2 ns: `Checker.SetupViolations` and `Checker.HoldViolations` fail, both deferred).
- **Deferred errors:** LibreLane's checker steps raise `DeferredStepError`: the step is failed,
  but the flow keeps running and fails at the end. The shim reports the step `fail`, says so in
  the diagnostic and continues; `flow_finished` has `ok: false`.

### 8. Artifacts
From the design formats a step changed (`nl`, `pnl`, `def`, `odb`, `sdc`, `lef`, `spef`, `gds`,
`klayout_gds`) and from files in its directory. Real file names (sky130A, 3.1.0.dev6):

| kind | file |
|---|---|
| `report_sta` | `OpenROAD.STA*`: `summary.rpt` and `<corner>/{max,min}.rpt` |
| `report_power` | `OpenROAD.STAPostPNR`: `<corner>/power.rpt` |
| `report_antenna` | `reports/antenna.rpt`, `reports/antenna_summary.rpt` |
| `report_drc` | `reports/drc.magic.{rpt,lyrdb}`, `reports/drc.klayout.{json,lyrdb}` |
| `report_lvs` | `reports/lvs.netgen.{rpt,json}` |
| `report_ir` | `irdrop.rpt` (`net-VPWR.csv`, `net-VGND.csv` beside it) |
| `report_synth` | `reports/stat.rpt` of `Yosys.Synthesis` |
| `report_manufacturability` | `manufacturability.rpt` |
| `render` | `KLayout.Render`'s png |
| `log` | `<step>.log` |
| `metrics` | `final/metrics.json` (sent by Rust after the run) |

### 9. Guards in `LibreLaneFlow`
- Learning PDKs are refused before anything is written (CLAUDE.md rule 5): LibreLane runs the Fab
  PDKs; Learning PDKs belong to ORFS (6B). The message names no "tapeout".
- The RAM guard (`librelane::ram`) estimates minimum and recommended memory from the PDK and the
  RTL size and compares it with the backend's: `/proc/meminfo` read through the backend (the WSL
  VM, Docker Desktop's VM or the host), plus `memory=` of `.wslconfig` for the WSL message. It
  only warns. `indie flow --check-ram [--json]` runs it alone.

## What real output contradicted in ADR-013
1. **"Stop at the first failed step."** Not for deferred errors (decision 7): later steps still
   run. The `Flow` doc comment should say "a failed step may or may not stop the flow".
2. **Step ids "unique within a flow"** hold only because LibreLane adds `-1`, `-2` to repeats
   (`OpenROAD.STAMidPNR`, `OpenROAD.STAMidPNR-1`...). The ids are not stable across LibreLane
   versions, so `indie.toml` should not store them.
3. **Metric table.** Names all exist; area needs `design__instance__area__stdcell` (the plain
   name includes fill and tap cells at the end); unsuffixed `ws`/`tns` are already the worst over
   corners, so no corner choice is needed; utilisation is a fraction, power watts, IR drop volts.
   The rows are now `confirmed`. `metrics.json` of LibreLane contains bare `Infinity`.
4. **Events.** `step_finished.metrics` carries raw LibreLane names under `extra` (decision 2);
   the normalised keys are filled in by Rust. `FlowStarted.steps` comes from the real flow;
   `LibreLaneFlow::steps` answers offline from an embedded list generated by
   `run_librelane.py --list-steps` and checked by an ignored test.
5. **`resume_from`** works, but means "the state of the step before X in that run", not "the
   final state of that run" (decision 3).
6. **`Flow::run` has no `LinuxWorkdir`**, only the `WorkdirHandle`, so it cannot call `sync_back`.
   `LibreLaneFlow::new` therefore takes the `Arc<dyn LinuxWorkdir>` next to the runner. Also, the
   generated inputs (`config.json`, the shim) are written to the host run directory inside
   `run()`, after `prepare`; a mirror (6G) will not see them unless `prepare` runs after them or
   the trait gains a "push these paths in" method. Pass-through (native, Docker) is unaffected.
7. **Artifact kinds**: see the table; `report_synth` and `report_manufacturability` are new,
   unknown kinds are tolerated by clients as ADR-013 says.

## Consequences
- LibreLane upgrades are a one-file change (the shim) plus the embedded step list and the metric
  table; both have tests that fail when the real flow differs (ignored tests, run against the
  engine image).
- The shim depends on three LibreLane internals: `Step.start` as the single entry point,
  `Flow.start(with_initial_state, tag, frm, to, skip)`, and the `__librelane__` logger with
  `register_additional_handler`. The first is the likeliest to change; the wrapper is 15 lines.
- Every run directory carries the shim that ran in it and a reproduction command.
