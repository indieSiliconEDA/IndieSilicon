# Autopilot: `indie build`

`indie build` takes a design from a request to a signoff report with a fixed pipeline. A model writes
and fixes the RTL; it does not run anything.

```text
indie build "a UART transmitter, 8N1"      the model writes RTL and a testbench, then the pipeline runs
indie build --rtl rtl/alu.v --tb tb/tb_alu.v   your files; no model is used
indie build --repair                       your project; the model may propose fixes for failures
```

## The pipeline is code

The steps always run in this order, through the same operations as the single commands:

`lint` -> `sim` -> `formal` -> `synth` -> `flow` -> `signoff`

- `formal` runs only when the RTL has assertions (or you pass `--formal`, or set `autopilot_formal = true`).
- `flow` and `signoff` need a `[pdk]` section and a clock (`[constraints]`); without them they are skipped, not
  failed. `indie build --check` (and the list above the Run button in the app) shows which steps would run now and
  what the others need.
- `--until sim` (or any other step name) stops early. Lint and simulation alone take seconds.
- The model never chooses the next step. It sees only the tools that read the project and `propose_edit`.

## What the model does

1. **Write.** From your prompt the model names the design after what it does and proposes `rtl/<name>.v`
   (for example `rtl/lfsr.v`) and a testbench `tb/tb_<name>.v`. A bigger design is split into modules, one file
   each (`rtl/alu.v`, `rtl/regfile.v`, ...), all used from the top module; up to 16 files in one round.
   Autopilot reads the module names from the files and adds an `indie.toml` change to the same proposal that sets
   `[project] top` and `[sim] top` to them (adding `[sim]` when the project has none, keeping your comments).
   When the testbench is not named `tb_<name>` for a top module under `rtl/`, the model is asked again.
2. **Repair.** When lint, sim, formal or synth fails, the model gets the errors, the end of the log and the
   current files, and proposes new file contents. The pipeline then restarts at lint. A failing `flow` or
   `signoff` is reported, not repaired: those need configuration choices from you.

To watch the model work, open **Autopilot monitor** (the screen icon under the AI assistant in the right-hand
bar). It shows, step by step, the model's text as it writes, each tool call (files it reads, files it proposes, shown as code) and each step's
result. In a terminal, `indie build` prints the same text and tool names as they come. A proposed file appears
when its tool call is complete, not letter by letter.

## You approve every file

All files of one model round are shown as one batch with their diffs, and nothing is written until you
approve it. In a terminal you get `Write these 2 file(s)? [y/N/d=show diffs]`. Only Verilog files
(`.v`, `.sv`, `.vh`, `.svh`) inside the project are accepted from the model, and a path with `..`, an absolute
path or a file under `runs/` is refused before you see it.

For unattended runs there is `--approve-all`. It is printed at the start, recorded in the run, and still
limited to those files. With `--json` and no `--approve-all`, the batch is printed as an event and the
command reads one line from standard input: `{"decision":"approve"}` or `{"decision":"reject"}`. If
there is no answer the run stops as `waiting_for_approval` and nothing is written.

## Limits

The run stops, and says which step failed, the last errors and what was tried, when a limit is reached.
Defaults, all under `[agent]` in `indie.toml`:

| Key | Default | Meaning |
|---|---|---|
| `autopilot_max_repairs` | 3 | repair rounds per failing step |
| `autopilot_max_steps` | 30 | step runs, including repeats after a repair |
| `autopilot_max_minutes` | 20 | time the model calls may take (flow time is not counted) |
| `autopilot_max_tokens` | 400000 | tokens over all model calls |

Ctrl+C cancels the model request and any running tool, and stops the process trees they started.

## What you get

Every run writes `runs/autopilot/<time>/` with `run.json` (so it appears in `indie runs`), `log.txt` and
`autopilot.json`: the prompt, the provider and model name, each step and attempt, the model calls with token
counts, every approval, the outcome and the timings. It holds no API key and no model text. The files the
model wrote are normal project files that you own.

The last step is a signoff report (`signoff.html` in the run folder). For a learning PDK
(asap7, nangate45, gt2n, osu025) it says "Predictive PDK, not manufacturable" and the run ends there.

## Events for other programs

`indie --json build ...` prints one JSON object per line: `started`, `step_started`, `step_finished`,
`model_request`, `model_activity` (live: the model's text, tool calls and their results), `model_response`,
`proposal_batch`, `approval`, `repair_attempt`, `stopped`, `finished`.
The desktop app reads the same events from `indie-core`. The exit code is 0 only when every step that
ran passed.

## Small local models

A 3B model on a laptop writes small blocks and often needs several repair rounds. The model is a
local server such as Ollama (`--provider local`, see [the agent security model](agent-security.md)).
Ollama's default context window is short; if the model seems to ignore the files, raise it in Ollama's
own settings. Start with `--until sim`.
