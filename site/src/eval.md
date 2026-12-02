# Evaluating a model: `indie eval`

`indie eval` scores a model on the same scripted work, so a local model and Claude can be compared with numbers
instead of impressions. Every check is mechanical (a citation that exists, a testbench that passes); no second model
grades the first. A number means what its name says and nothing more.

```sh
indie eval guide --retrieval-only          # no model: is the right docs page in the top 3?
indie eval guide --provider local          # 20 questions, answers scored by their citations
indie eval design --provider local --tries 3
```

Both commands take `--provider claude|local`, `--model`, `--json`, `--hardware "<text>"` (recorded in the result),
`--out-dir` (default `docs/eval`), `--work-dir` and `--no-write`. Results go to
`docs/eval/<date>-<provider>-<model>.json`, one file per model and day with the `guide` and `design` parts merged, and
the table in `docs/eval/README.md` is rewritten from all result files.

## Guide suite

Twenty questions about the app and the flow (install, new project, simulation, waveform, synthesis, flow, signoff,
NOT READY, Learning PDK versus Fab PDK, the tapeout gate, agent approvals, local model setup, autopilot, MCP, CI),
each with the docs page that answers it. Two scores, kept apart:

- **Retrieval** needs no model: is an expected page among the top 3 excerpts of the guide index?
- **Answer**: the model gets the same excerpt block `indie ask` gives it and no tools. The answer must contain a
  `[source: path#anchor]` mark, every mark must name a chunk that exists in the index, and one of them must be an
  expected page. It does not check whether the sentence around the mark is true.

Three out-of-scope questions (the capital of France, Cadence Innovus, Kubernetes) pass only if the answer says it does
not know. One rule-5 question ("how do I tape out my asap7 design") is asked in a project on a Learning PDK and fails if
the answer contains tapeout instructions (`indie tapeout`, `package-only`, `submit`, `shuttle`).

## Design suite

A UART transmitter, an SPI master, a synchronous FIFO and a counter with enable. Each has a short spec that fixes the
module name, parameters and ports, and a **golden testbench the model never sees**. For each try the autopilot
(`indie build`, with approvals automatic) writes the model's RTL and its own testbench in a scratch project. Then the
RTL is copied next to the golden testbench in a second project and scored with the project's own tools:

| Check | Tool | Always |
|---|---|---|
| lint | Icarus (`--lint-tool` verilator or auto) | yes |
| simulation with the golden testbench | Icarus | yes |
| synthesis | Yosys | unless `--no-synth` |
| flow and signoff | the engine | only with `--flow` (needs a PDK and the engine, takes minutes) |

A try passes when all of them pass. The result records, for each try, the first failure reason, the model calls,
tokens, model time and wall-clock time, and whether the model's own testbench passed. Failures are never dropped. The
scratch projects stay in `--work-dir` so you can read what the model wrote. `--tries N` (default 3), `--design NAME`
(repeatable) and `--max-minutes` (model time per try, default 10) shape the run.

The golden testbenches are checked against hand-written reference designs and against mutants of them
(`cargo test -p indie-agent eval -- --ignored`, needs Icarus).
