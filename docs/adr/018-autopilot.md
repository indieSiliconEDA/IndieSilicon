# ADR-018: autopilot is a fixed pipeline with a model on a leash

Status: accepted (2026-12-01, task Q2-autopilot).

## Context
`indie build "<prompt>"` should take a request like "build me a UART transmitter" to a signoff report with a small local
model. A small model cannot be trusted to choose what runs next, and hard rules 4 and 5 apply: no raw shell, every file
write is a proposal a person approves, and a Learning PDK never meets tapeout wording.

## Decision
- **The pipeline is code.** `indie_core::autopilot` runs `lint -> sim -> formal -> synth -> flow -> signoff` through the
  existing operations. A step with nothing to do (no assertions, no `[pdk]`) is skipped, not failed. The model is
  consulted in exactly two places: writing the first RTL and testbench, and repairing after a failing lint, sim, formal
  or synth step. After a repair the pipeline restarts at lint.
- **The model sits behind a port.** `indie-agent` depends on `indie-core`, so core defines `Author` (one blocking call:
  task in, proposed edits and token counts out) and `indie-agent::autopilot::ProviderAuthor` implements it with the
  existing `Orchestrator`. The author gets a filtered tool host (`project_info`, `list_files`, `read_file`, `search`,
  `read_run`, `propose_edit`): it cannot run a tool, so it cannot pick a pipeline step. That also keeps the tool
  schema small for small context windows.
- **Files are fixed by the engine.** RTL goes to `rtl/<top>.v`, the testbench to `tb/tb_<top>.v`; the engine proposes the
  `[sim]` section when the manifest has none. Only `.v`, `.sv`, `.vh`, `.svh` files are accepted from the model, and every
  proposal is rebuilt with `make_edit` (containment check and a fresh diff) before anyone sees it.
- **Approval is an API.** The engine emits `AutopilotEvent`s to a sink and asks an `Approver` for a `Decision`
  (`approve`, `reject`, `pending`) once per batch (all proposals of one model round). Nothing is written before
  `approve`. `pending` stops the run as `waiting_for_approval`. The CLI implements a terminal prompt, a JSON-lines
  stdin reader and `--approve-all` (opt-in, printed in a banner, recorded in the run record); the desktop app implements
  the same trait over its own channel. Core has no CLI code. `indie ask` still has no `--yes`; unattended approval is
  limited to autopilot and to files the model may write.
- **Bounds.** `[agent]` keys `autopilot_max_steps` (30), `autopilot_max_repairs` (3 per step), `autopilot_max_minutes`
  (20, model calls only; the flow keeps `flow_timeout_s`) and `autopilot_max_tokens` (400000). On exhaustion the run
  stops, says which step failed, what the last diagnostics were and what was tried.
- **Rule 5.** The run ends at a signoff report. For a Learning PDK the report says "Predictive PDK, not manufacturable" and
  nothing in events, report or prompts mentions tapeout. For a Fab PDK, after signoff is ready, `finished` carries a
  `next_step` naming the existing `indie tapeout ... --package-only` command; core never runs it, so its hard gate is
  the only gate and a person starts it.
- **Run record.** `runs/autopilot/<stamp>/` holds the usual `run.json`, `log.txt` and an `autopilot.json` with prompt,
  provider and model name, steps, attempts, model calls, approvals, outcome and timings. No API keys or response text
  are stored.

## Consequences
- The desktop panel (Q4) renders the event stream and implements `Approver`; it needs nothing else from the CLI.
- Flow and signoff failures are not repaired by the model (that needs config choices, not RTL edits): the run stops and
  reports.
- Model writes to other files (scripts, `indie.toml`) are refused. This is narrower than `propose_edit`, on purpose.
