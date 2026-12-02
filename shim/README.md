# shim: the process that drives LibreLane

Owner: task 6A-librelane. Design and reasoning: `docs/adr/015-librelane-shim.md`. This folder
holds the Python shim that runs **inside the Linux backend** (engine container, WSL distro or
Linux host), imports LibreLane 3.x and runs its Classic flow through the Python API. The Rust
side (`indie-flow`, `LibreLaneFlow`) embeds these files and copies them into every run directory
(`runs/flow/<ts>/shim/`), so a run always carries the code that ran it.

ORFS (6B) does not use the shim: it runs `make` targets.

## Files

| File | What |
|---|---|
| `run_librelane.py` | entry point, run by path so its directory is on `sys.path` |
| `indie_shim/librelane_runner.py` | request, observer (wraps `Step.start`, logging handler), resume logic |
| `indie_shim/events.py` | the JSON-lines writer; claims stdout so nothing else can write to it |
| `indie_shim/env.py` | puts the tool directories on PATH when the process has no login shell |
| `data/classic_steps.json` | output of `run_librelane.py --list-steps` (embedded in Rust; an ignored test compares it with the real flow) |
| `tests/` | pytest with LibreLane mocked: `cd shim && python -m pytest -q` |

## Invocation

```
env PDK_ROOT=<root> python3 run_librelane.py --request <run dir>/request.json
python3 run_librelane.py --list-steps            # JSON, no PDK needed
```

`request.json` (all paths are Linux paths; written by `indie-flow`):

```json
{"version":1,"flow":"Classic","config":".../config.json","design_dir":"/work",
 "pdk":"sky130A","pdk_root":"/foss/pdks","std_cell_lib":"sky130_fd_sc_hd",
 "run_dir":"/work/runs/flow/20261127-101500",
 "from":null,"to":null,"skip":[],"resume_from":null}
```

`config.json` is a plain LibreLane configuration. The shim never reads `PDK_ROOT` from the
environment: `pdk_root` comes from the request. Cancellation: the Rust side kills the process
tree; on SIGTERM/SIGINT the shim stops its children and sends `flow_finished` with
`cancelled: true`.

## Event protocol

stdout carries **JSON lines**, the schema of `indie_flow::FlowEvent` (`event` tag). stderr is
free text. Real output of a sky130A run:

```json
{"event":"flow_started","flow":"classic","run_dir":"/work/runs/flow/T2","steps":[{"id":"Yosys.Synthesis","name":"Synthesis","optional":false,"description":"..."}]}
{"event":"step_started","id":"Yosys.Synthesis"}
{"event":"step_log","id":"Yosys.Synthesis","line":"..."}
{"event":"diagnostic","id":"OpenROAD.Floorplan","diagnostic":{"severity":"warning","tool":"openroad","code":"ORD-2056","message":"..."}}
{"event":"artifact","id":"Yosys.Synthesis","kind":"netlist","path":"/work/runs/flow/T2/06-yosys-synthesis/spm.nl.v"}
{"event":"step_finished","id":"Yosys.Synthesis","state":"ok","duration_ms":2059,"metrics":{"extra":{"design__instance__area":3019.1456}}}
{"event":"flow_finished","ok":true,"cancelled":false,"summary":"flow complete"}
```

Rules:

1. Order: `flow_started`; per step that runs `step_started`, any number of `step_log`,
   `diagnostic`, `artifact`, then `step_finished`; a step that does not run gets only
   `step_finished: skipped`; `flow_finished` last. One step is open at a time. Sub-steps of
   LibreLane's composite steps are not reported.
2. `state` in `step_finished`: `ok`, `warn`, `fail`, `skipped`.
3. **Metrics are raw.** `metrics.extra` has LibreLane's own names and values, only those that
   changed since the previous step. The Rust side maps them (`LIBRELANE_METRICS`). Non-finite
   numbers are the strings `"inf"`, `"-inf"`, `"nan"`.
4. Paths are Linux paths; Rust maps them to host paths and drops those outside the project.
5. A failed step has one `diagnostic` (severity error, `code` = step id) with LibreLane's message
   and the last 40 lines of the step log. A *deferred* failure (checker steps) does not stop the
   flow; later steps still run and `flow_finished` has `ok: false`.
6. Exit code 0 when `flow_finished` was sent, whether or not the design passed; 3 when the shim
   itself could not run (LibreLane missing, bad request): the reason is on stderr.
7. A JSON object with an unknown `event` is a protocol error on the Rust side, on purpose.
