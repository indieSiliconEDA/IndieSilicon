# IndieHarness

IndieHarness is part of IndieSilicon 0.2.0. It runs bounded physical-design
experiments, records the evidence behind each trial, and lets you choose which
tradeoff to adopt. The optimizer runs standard LibreLane flows with a fabrication
PDK. Its experiment worker and local history search run without a model.

## Run an optimization campaign

Open a project in Studio and choose **Implement → Flow → Optimization**. Preview
the campaign and authorize it. The local worker continues if you close Studio.
Reopen the panel to see its current step, pause between trials, resume, or cancel.

From the project directory, the same workflow is available in the CLI:

```sh
indie optimize plan
indie optimize start overnight
indie optimize status overnight
```

The default budget is six runs over twelve hours, including the baseline and
one clean confirmation. The worker snapshots the project inputs and varies
reviewed physical settings in isolated workspaces. The campaign keeps RTL and
verification inputs fixed. Changing the original project inputs can make the
campaign stale.

When the search finishes, compare timing, reported power, standard-cell area,
physical checks, and functional verification. The change from baseline is shown
in Studio. The CLI can compare any two recorded trials:

```sh
indie optimize compare-trials overnight 1 2
indie optimize confirm overnight 2
indie optimize propose overnight
```

In this example, trial 2 is the candidate you selected. A clean confirmation
runs the whole flow again. In Studio, review the resulting diff and approve it
to apply the settings. In the CLI, `indie optimize propose overnight --apply`
asks for approval before writing the reviewed settings to `indie.toml`.

Use `indie optimize pause overnight`, `resume overnight`, or `cancel overnight`
to control the worker. After a worker crash, check for still-running EDA
processes, including inside WSL if you use it, before using
`indie optimize recover overnight --tools-stopped`. This preserves completed
attempts and accounts for the interrupted run.

## Verification and checkpoint reuse

Existing `[sim]`, `[test]`, `[formal]`, and `[equiv]` sections supply the
campaign's functional checks. A configured check that fails or lacks a passing
result blocks qualification. A simulation testbench must print an explicit
`PASS` after checking its results. Projects with no configured functional
checks receive physical qualification only.

Use `[optimization].verification_inputs` for project-relative test data and
helpers that need to be part of the snapshot. Use
`[optimization].routed_cell_models` to list the ordered, project-relative
Verilog models required to run the `[sim]` testbench against the trial's final
routed netlist. That check is functional gate-level simulation without SDF
back-annotation.

For supported post-global-route repair and timing changes, the worker can
reuse the saved LibreLane state before the first affected step. It validates
the relevant settings, runtime inputs, backend and state artifacts, and falls
back to a fresh run when validation fails. Confirmation always starts fresh.

## Search local history and compare archived runs

Keep numbered Markdown bug-log rows in your project, then import and search them:

```sh
indie optimize import-memory BUG-LOG.md
indie optimize memory "fanout"
```

Search ranks keyword matches and expands reviewed EDA concepts such as fanout
and load count. Imports and campaign records are stored under `.indie/harness`.
The `pd` [MCP profile](mcp.md) exposes `memory_search`,
`optimization_status`, and `optimization_compare` to external clients.
Only connect a client or model you trust with the evidence it can read.

`indie optimize inspect RUN_DIRECTORY` reads a LibreLane run directory.
`indie optimize compare BEFORE AFTER` accepts run directories, saved trial records
and supported extracted acceptance reports. Missing measurements stay
unavailable. Timing deltas require matching recorded corners, and area deltas
require the same area definition. Check activity assumptions before comparing
power across revisions.

## Run a custom LibreLane recipe

Use `indie flow --recipe src/config.json` for a trusted project-local Classic
recipe with custom clocks, separate PnR and signoff SDC files, macro inputs,
or step substitutions. Supply `--plugin PATH --plugin-sha256 HASH` for registered
project steps. Review the Python plugin and its helpers because they run with
your EDA account's privileges. Use `--to STEP_ID` to stop after a step, including
one registered by the plugin.

Run custom recipes explicitly from the CLI. Campaign execution and checkpoint
reuse cover standard LibreLane projects. You can still compare archived
custom-flow reports.

## Trace RTL and evaluate model-assisted diagnosis

Use `indie hierarchy` to build the elaboration index, then use
`indie debug find_signal --signal count` or
`indie debug trace_back --signal tb.dut.count`. Supply a VCD or FST path and a
sample time to attach recorded values. Structural traces stop at sequential
drivers. The `debug` MCP profile exposes these queries, waveform changes and
formal counterexample summaries.

`indie bench --fixtures-only` checks the included synthetic cases and grader.
`indie bench --provider local --model MODEL --tries 3` compares tool access with
and without the harness and its memory. Reports record answer correctness,
successful evidence reads, wall time and provider-reported token counts. The
initial pilot established a baseline. It did not establish a speed or accuracy
gain.
