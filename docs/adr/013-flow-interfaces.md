# ADR-013: Flow and signoff interfaces

Status: accepted (2026-11-27)

## Context
Wave 3 to 5 build the RTL-to-GDS flow (6A LibreLane, 6B ORFS, 6C and 6D UI, 6E history,
6F agent tools, 6G WSL mirror) and the signoff dashboard (7A to 7C). They run in parallel, so
they need fixed interfaces first. This ADR describes those interfaces and why they look the
way they do. The code is in `crates/indie-flow` and `crates/indie-signoff`. There is no flow
logic in either: the real flows are stubs that return "not implemented (task ...)".

Related decisions: ADR-002 (backends), ADR-004 and ADR-007 (diagnostics, run directories),
ADR-008 (mirror the project into the Linux backend), ADR-009 (LibreLane through a shim, ORFS
through `make`), ADR-010 and ADR-014 (PDKs on demand, `PdkManager`), ADR-012 (engine image).

## What is validated and what is not
Read this first. Nothing here was run against a real flow. The engine image (9B) was never
built and no PDK was ever installed (5A's real install was skipped), so no LibreLane or ORFS
produced any output while these contracts were written.

- **Unvalidated:** every name and unit in the metric mapping tables
  (`LIBRELANE_METRICS`, `ORFS_METRICS` in `metrics.rs`, all rows `confirmed: false`); the shim's
  event protocol (`shim/README.md`) as an accurate picture of what LibreLane's Python API can
  report per step; the list of step ids (the fake's names are illustrative); the claim that
  `run from step X` can be done by reusing a previous run's state; the artifact kind names that
  signoff reads. 6A and 6B must confirm each against real output and change the contract
  (through the integrator) where it is wrong.
- **Tested:** everything that is pure logic: step planning, event JSON, the line parser, metric
  mapping arithmetic on made-up input, workdir path mapping, run directory naming, config from
  `indie.toml`, the manufacturing-ready gate, the fake flow.

## Decisions

### 1. `indie-flow` does not depend on `indie-core`
`indie-core` owns the agent tool layer (`IndieToolHost`) and `Workspace`. 6F adds flow tools
to it, so `indie-core` will depend on `indie-flow`. The reverse dependency would be a cycle.
`indie-flow` therefore depends only on `indie-project`, `indie-exec`, `indie-tools` (for
`Diagnostic`) and `indie-pdk`. Consequences:

- Flows take what they need through the request (`FlowConfig`, `WorkdirHandle`) and from
  `indie-exec`, not through `Workspace`.
- `FlowResult` reuses `Diagnostic` and the `CancelToken` from `indie-exec`, and serialises to a
  `run.json` with the keys of `indie_core::RunRecord` (`FlowResult::to_run_json`, `op = "flow"`),
  so `read_run`, `latest_run` and the run history treat flow runs like every other run. It is
  not the `RunRecord` type itself, and `indie-flow::rundir` repeats the ten lines of directory
  naming (`runs/flow/<timestamp>/{log.txt,run.json}` and `latest`) that `RunCtx` has. A test
  pins both. If that duplication ever hurts, move `RunCtx` down into a small crate; do not add
  the cycle.
- The CLI (`indie flow`) and `indie-core` glue pick the pieces: `Catalog::find` for the PDK,
  `PdkManager::paths`, a `LinuxWorkdir`, then `FlowConfig::from_project`.

### 2. The `Flow` trait
```rust
trait Flow: Send + Sync {
    fn id(&self) -> &str;
    fn steps(&self, cfg: &FlowConfig) -> Vec<StepInfo>;
    fn run(&self, req: FlowRequest, events: FlowSink<'_>, cancel: &CancelToken) -> Result<FlowResult>;
}
```
- `steps` needs no tools and no installed PDK, so the flow graph (6C) can be drawn for a
  project that has never run.
- `events` is `&(dyn Fn(&FlowEvent) + Sync)`, the same shape as `indie_core::EventSink`, because
  a flow reads process output on a second thread.
- A failing design is `Ok(FlowResult { ok: false })`. `Err` means "could not run": bad request,
  no backend, PDK missing. A bad request fails before the first event.
- Cancellation (rule 6): check the token between steps, hand it to every process, kill the whole
  process tree, return `cancelled: true`.
- The full contract (event order, who syncs what back) is the doc comment on `Flow`.

### 3. `FlowRequest`
`{ from_step, to_step, skip, resume_from, run_dir, workdir, config }`. Beyond the prompt's
list I added:

- `resume_from`: "rerun from CTS" only means something if the earlier steps' results come from
  somewhere, so starting at any step but the first requires an earlier run directory.
  `plan_steps` enforces this. Whether LibreLane can resume from another run's state the way
  this assumes is unvalidated (6A).
- `workdir: WorkdirHandle`: the flow must know where the project is for the Linux tools.
- `config: FlowConfig` holds the engine, the design (top, sources, clock from `[constraints]`),
  the PDK **name and class**, the standard cell library, optional `PdkPaths` and the
  `[flow.config]` passthrough. The PDK input is `indie_pdk::PdkPaths` from
  `PdkManager::paths(name, std_cell_lib)`: absolute Linux paths found by listing the installed
  tree, never concatenated, plus `PdkPaths::env()` (`PDK_ROOT`) to pass with `env_prefix`. Flows
  must not read `PDK_ROOT` from the environment. `pdk_paths` is `None` only for `Flow::steps`.
- The PDK class travels in the request, copied from the catalogue (`Pdk::class`). No code in the
  flow or signoff layer tests a PDK name. `PdkClass::is_manufacturable()` stays the single
  source of truth (CLAUDE.md rule 5).

`plan_steps(steps, &req)` turns from/to/skip into `Run | Reuse | Skip` per step and rejects
unknown ids, skipping a non-optional step, from after to, and a missing `resume_from`. Every
flow and the fake use it, so the semantics cannot drift between engines.

### 4. Steps, states, events
`StepInfo { id, name, optional, description }`; `StepState { Pending, Running, Ok, Warn, Fail,
Skipped }` (`Skipped` also covers "reused from an earlier run" and "an earlier step failed").

`FlowEvent` is a tagged JSON enum: `FlowStarted` (with the whole step list), `StepStarted`,
`StepLog { id, line }`, `StepFinished { id, state, duration_ms, metrics }`, `Diagnostic`,
`Artifact`, `FlowFinished`. The prompt's `...` became `Diagnostic` and `Artifact`: the
Problems panel (ADR-004) and signoff (which needs report paths) need them as the run goes,
not only at the end. `FlowEvent` is also the **wire format of the shim**: the Python side
emits the same JSON, and `FlowEvent::parse_line` reads it (plain text lines are log text, a
malformed object is an error so protocol drift is loud). One type means the CLI's `--json`
stream, the app's events and the shim cannot diverge. Paths in shim events are Linux paths;
6A maps them with `WorkdirHandle::linux_to_host`.

`ResultBuilder` folds the event stream into a `FlowResult`; flows feed it every event they
send, so the result and the stream agree by construction.

### 5. `FlowMetrics`
Fixed keys and units: `area_um2`, `util_pct` (percent), `wns_ns`, `tns_ns`, `whs_ns`,
`wirelength_um`, `drc_count`, `antenna_violations`, `power_mw`, `ir_drop_mv`, plus `extra` for
anything engine-specific. Unset means "not reported", never zero. Mapping tables (to be
confirmed by 6A and 6B; every row says where its guess comes from):

| Key | LibreLane 3.x `metrics.json` | ORFS `metrics.json` | Scale |
|---|---|---|---|
| `area_um2` | `design__instance__area` | `finish__design__instance__area` | 1 |
| `util_pct` | `design__instance__utilization` | `finish__design__instance__utilization` | 100 (fraction assumed) |
| `wns_ns` | `timing__setup__ws` | `finish__timing__setup__ws` | 1 |
| `tns_ns` | `timing__setup__tns` | `finish__timing__setup__tns` | 1 |
| `whs_ns` | `timing__hold__ws` | `finish__timing__hold__ws` | 1 |
| `wirelength_um` | `route__wirelength` | `detailedroute__route__wirelength` | 1 |
| `drc_count` | `route__drc_errors` | `detailedroute__route__drc_errors` | 1 |
| `antenna_violations` | `antenna__violating__nets` | `detailedroute__antenna__violating__nets` | 1 |
| `power_mw` | `power__total` | `finish__power__total` | 1000 (watts assumed) |
| `ir_drop_mv` | `ir__drop__worst` | none (separate PSM step) | 1000 (volts assumed) |

Known gaps: LibreLane writes per-corner variants (`..__corner:<name>`), so 6A must choose the
worst corner; "DRC count" differs between OpenROAD's detailed router and Magic/KLayout signoff
DRC, and the metric here is the router's. Signoff DRC comes from `indie-signoff`, not from this
field.

### 6. `LinuxWorkdir`
```rust
trait LinuxWorkdir: Send + Sync {
    fn id(&self) -> &str;
    fn prepare(&self, project: &Project, cancel: &CancelToken) -> Result<WorkdirHandle>;
    fn sync_back(&self, handle: &WorkdirHandle, paths: &[PathBuf]) -> Result<()>;
    fn cleanup(&self, handle: &WorkdirHandle) -> Result<()> { Ok(()) }   // default
}
```
`prepare` takes `&Project`, not the prompt's `ws`, for the dependency reason in decision 1.
`WorkdirHandle { kind, host_root, linux_root }` maps paths both ways
(`host_to_linux`, `linux_to_host`; `..` and paths outside the root give `None`).
`PassThrough` uses the project directory as is: `PassThrough::docker()` (`/work`, the mount of
the Docker backend), `PassThrough::native()` (a Linux host; refuses to prepare elsewhere) and
`PassThrough::at(path)`. `sync_back` there only checks that the list is relative and inside the
workdir. 6G implements the WSL mirror (`WslMirror`, ADR-008). A flow calls `sync_back` for its
run directory after every run, including failed and cancelled ones.

### 7. `indie-signoff` and the gate
`SignoffResult { checks }`, `Check { kind, scope, status, summary, details, source_reports }`
with `CheckKind { Sta, Drc, Lvs, Antenna, IrDrop, Power, MaxSlewCapFanout, Precheck }` and
`CheckStatus { Pass, Fail, NotRun }`. `scope` (not in the prompt) names the corner of an STA
check or the deck of a DRC check, because one kind legitimately appears several times.
`details` is free-form JSON for drill-down and is never read by the gate.

`manufacturing_ready(result, pdk_class) -> Readiness { ready, blockers, notes }` is
implemented and tested now:

1. `!pdk_class.is_manufacturable()` is a blocker, whatever the checks say. Learning PDKs are
   never ready. The same blocker list still names every other problem.
2. Required kinds (ROADMAP 3.2): `Sta`, `Drc`, `Lvs`, `Antenna`, `MaxSlewCapFanout`. A missing
   required check is a blocker. `NotRun` is never a pass. Several checks of one kind (corners,
   decks) must all pass.
3. `IrDrop` and `Power` block only when they fail. `Precheck` blocks when it fails.
4. Every blocker is listed in text. `ready` is true exactly when there are none.
5. The default gate does not require the shuttle precheck (it exists only after Phase 8's
   shuttle wizard), so a `true` there means "signoff-clean on a manufacturable PDK", and
   `notes` carries "the shuttle precheck has not run: this is not yet a verified shuttle
   submission". `manufacturing_ready_with(.., &GatePolicy::with_precheck())` is the full
   ROADMAP 3.2 gate for 8B. 7B/7C must show the notes next to any "ready" badge. `FabExperimental`
   can be ready but carries the experimental-PDK banner in `notes`.

The gate cannot know whether all PDK corners were checked, only that every STA check present
passed. 7A must emit one `Sta` check per corner the PDK defines, and a `NotRun` for a corner
whose report is missing.

### 8. `[flow]` in `indie.toml`
`engine = "auto" | "librelane" | "orfs"` (existing) and a passthrough table
`[flow.config]`, stored as a `toml::Table` and given to the engine unchanged as JSON.
`indie-project` does not interpret or validate the keys: the engine knows its variables.
`select_engine` resolves `auto` from the PDK catalogue (`Flow::Librelane` or `Flow::Orfs`).
Engine values are validated there, not at parse time, because `indie-project` cannot see the
catalogue.

### 9. `FakeFlow`
Feature `test-util`: a scripted flow that follows the same contract (plan, events, skip after a
failure, cancellation) with no process and no disk writes. `FakeFlow::sample()` has eight steps
shaped like a LibreLane flow; `sample_failing_at(id, msg)`; `sample_request(run_dir)` and
`sample_request_for(run_dir, pdk, class)` build requests. UI and CLI tasks build against it.

## Consequences
- 6A, 6B, 6E, 6G, 7A and the UI tasks can start at the same time: each owns a stub file (listed
  in `docs/status/W3-contracts.md`) and imports the types above.
- Contract changes after this point go through the integrator, not through a task that needs one.
  The likely ones are in the unvalidated list above.
- Duplicated run-directory code (decision 1) is accepted to avoid a dependency cycle.

## Amendments after the first real runs (6A, 2026-11-30)
Real LibreLane runs contradicted parts of this ADR. ADR-015 has the details.
- A failed checker step does not stop the flow: LibreLane defers those errors and runs on.
  The run is still `ok: false`.
- Step ids are unique only because LibreLane appends `-1`, `-2` to repeated steps.
- `Flow::run` gets no `LinuxWorkdir`; a flow takes it in its constructor.
- Inputs generated inside `run()` do not reach a copying workdir (6G must add a way to push
  them).
- LibreLane's `metrics.json` contains bare `Infinity`; readers must accept it.
