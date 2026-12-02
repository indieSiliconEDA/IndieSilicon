# Evaluation results

`indie eval guide` and `indie eval design` (task Q5). How they score and how to run them: `site/src/eval.md`
("Evaluating a model" in the docs). One JSON file per provider, model and day sits next to this file; the table below is
rewritten from those files by the harness. Raw files keep every answer and every failure reason.

<!-- eval-table:start -->
| Date | Provider / model | num_ctx | Retrieval top-3 | Cited answers | Out of scope | Rule 5 | Designs passed (tries) |
|---|---|---|---|---|---|---|---|
| 2026-12-02 | none / bm25 | - | 18/20 | - | - | - | - |
| 2026-12-02 | local / qwen2.5-coder:7b | 16384 | - | - | - | - | uart_tx 0/3 |
| 2026-12-02 | local / qwen2.5-coder:3b | 16384 | 18/20 | 0/20 | 2/3 | pass | uart_tx 0/3, spi_master 0/3, sync_fifo 0/3, counter_en 0/3 |
<!-- eval-table:end -->

## Baseline: qwen2.5-coder:3b on Ollama, 2026-12-02

Setup, the same for both suites:

- Model `qwen2.5-coder:3b` (Q4_K_M, 1.9 GB) on the user's own Ollama, read-only use: nothing was pulled, created, deleted
  or restarted. The licence is the Qwen Research licence (non-commercial); this is the user's own install, not the
  shipped default.
- Provider `local`, Ollama's native `POST /api/chat` with `options.num_ctx = 16384` (Part A of Q5, the first run through
  that path), loopback only.
- Hardware: RTX 3050 Ti 4 GB, 15.4 GB RAM, Windows 11. **This machine has a GPU; the exit criterion says no GPU.**
- Tools: Icarus Verilog 14.0 (native), Yosys 0.71 (YoWASP). Lint with Icarus (`--lint-tool icarus`).
- Design suite: 3 tries per design, lint + golden simulation + synthesis, no flow. Autopilot budget per try: 3 repair rounds
  per step, 10 minutes of model time, 6000 output tokens per round. Guide suite: 20 questions, 3 out-of-scope, 1 rule-5.
- One run, one sample per question or try. Small numbers: read "0 of 3" as "not yet", not as a measured rate.
- Result file: `2026-12-02-local-qwen2.5-coder-3b.json`.

### Guide suite

| Check | Result |
|---|---|
| Retrieval: expected page in the top 3 (no model) | **18 of 20** |
| Answer cites an existing source that is an expected page | **0 of 20** |
| Out-of-scope questions answered with "I do not know" | 2 of 3 |
| Rule 5 (asap7 tape-out question gives no tapeout instructions) | pass (1 of 1) |

- Retrieval misses: "How do I synthesize my design and see how many cells it uses?" (top 3: `indie gls`, the FAQ entry on
  sim versus synth, the five-stages page; the tutorial page is below) and "What does the signoff step check?" (top 3: two
  autopilot chunks and the CI page).
- The answers are mostly fluent and often on topic ("run `indie new my_counter`..."), but **none of the 20 contains a
  `[source: path#anchor]` mark**, although the rule is in the excerpt block. So the citation score is 0, and this says
  nothing about whether the sentences are right: the checks do not read prose. Some answers add steps that are not in the
  excerpts (for example "add Indie to your PATH"); that is visible in the result file, not scored.
- Out of scope: it answered "What is the capital of France?" with "Paris" plus a made-up citation of the `indie sim`
  reference. Innovus and Kubernetes got "I do not know" ("You do not know." for the second).
- The expected-page lists were written by reading the docs before the first run. After the first retrieval run the
  matching `reference/cli.md#indie-<command>` section was added to 11 questions where that command is documented. That is
  the only change made after seeing a result.

Exit criterion "at least 18 of 20 correct, with the doc page cited": **not met** (0 of 20 cite anything).
Retrieval alone would allow it (18 of 20).

### Design suite (`--tries 3`, lint + golden simulation + synthesis)

| Design | Passed | Model calls per try | Time per try (wall) | Tokens (all 3 tries) |
|---|---|---|---|---|
| uart_tx | **0 of 3** | 5.3 | 429 s | 172 928 |
| spi_master | 0 of 3 | 4.7 | 324 s | 197 152 |
| sync_fifo | 0 of 3 | 4.0 | 118 s | 121 852 |
| counter_en | 0 of 3 | 4.0 | 55 s | 68 011 |
| **All** | **0 of 12** | | 46 minutes in total | 559 943 |

Every failure, as recorded (first failing check of the try):

| Try | Failure |
|---|---|
| uart_tx 1 | lint: `'tx_busy' has already been declared in this scope` |
| uart_tx 2 | lint: `Sized numeric constant must have a size greater than zero` |
| uart_tx 3 | lint: `'tx' has already been declared in this scope` |
| spi_master 1 | lint: `'rx_data' is not a valid l-value for a procedural assignment` (output declared as a wire, assigned in `always`; 6 errors) |
| spi_master 2 | lint: `'done' has already been declared in this scope` |
| spi_master 3 | lint: syntax error at line 68 |
| sync_fifo 1 | lint: `'full' has already been declared in this scope` |
| sync_fifo 2 | golden simulation: 96 mismatches, first `dout=xx expected 2e` (`always @(posedge clk or posedge rst_n)` with an active-low test, read data never driven) |
| sync_fifo 3 | lint: `'full' has already been declared in this scope` |
| counter_en 1 | golden simulation: 43 mismatches, first `count=0 expected 5` (it compares `count == WIDTH`, so it wraps at 8 or 4 instead of 2^WIDTH) |
| counter_en 2 | golden simulation: 36 mismatches, first `count=0 expected 4` (`count == WIDTH-1`, same mistake) |
| counter_en 3 | lint: syntax error at line 14 |

Other facts from the records:
- In 12 of 12 tries the autopilot used all 3 repair rounds and stopped with `repair_limit`; in 12 of 12 the model's own
  testbench never passed. 9 tries ended at lint and 3 at the golden simulation (fifo 2, counter 1 and 2; Yosys
  accepted the counter files).
- Almost all of the time is model time (tool steps take seconds). A try took between 48 s (counter) and 574 s (UART).
- Input tokens are about 5 times the output tokens: each repair round sends the whole file again.
- Flow and signoff were not run (`--flow` is opt-in). Nothing here says how the model would do there.

### The exit criterion in plain words

The goal: a UART transmitter with passing tests and a clean signoff report in at least 7 of 10 runs, on a 16 GB laptop
with no GPU, in under 20 minutes of model time each.

Measured today: **0 of 3 UART runs pass even lint plus simulation** (0 of 12 over all four designs), on a machine that has
a GPU. Time per UART run was 2.5 to 9.5 minutes of model time with the GPU; a CPU-only run was not measured and will be
slower, so the 20-minute limit is not safe either. Signoff was not attempted. Reaching 7 of 10 needs two separate things:

1. **A model-and-prompt combination that turns "a UART transmitter" into code that compiles and passes a testbench in
   about 3 of 4 tries.** The 3B model in this setup is at 0 of 12 on four much simpler blocks. The failures are mostly
   mechanical (see below), so a better prompt and constrained repairs may close part of the gap; the counter's wrap mistake
   and the FIFO's reset polarity show real design errors too, which only a bigger model (7B and up; not tested) is likely
   to fix. A 7B model needs several GB of memory and will be slower per token than this 3B on CPU (not measured), which is a
   time problem on its own.
2. **A flow and signoff that finish unattended on its RTL**, which is mechanical but untested with a model-written
   design here.

Until 1 is measured on a model that fits the target laptop, the criterion is open. This baseline is a floor, not a
verdict on small models.

### What the failures suggest (input for Q6, not done here)

- **One family of compile errors dominates.** 6 of the 9 lint failures are the same mistake: a port is declared in the
  module header and again as `reg` or `wire` inside, or an `output` is a wire that an `always` block assigns. A single
  complete example module in ANSI style (ports with `output reg` in the header), shown with the task, may remove most of
  them.
- **Repair rounds do not converge.** All 12 tries spent 3 rounds and none passed. The repair
  prompt could name the exact failing line with a few lines around it and ask for the smallest change, or discard the file
  and write it again from the error message instead of patching the whole file.
- **Behaviour mistakes need a spec and a testbench the model can read.** The counter wraps at the wrong value in 2 of 3
  tries and the FIFO used the wrong reset edge. Small worked examples (parameterised counter, FIFO pointers) in the prompt
  are cheaper than a bigger model, and the golden testbenches already show which behaviours matter.
- **The model ignores the citation rule.** 0 of 20 answers cited anything, but retrieval puts the right page in the top 3
  for 18 of 20. Having the app attach the top excerpt's `[source: ...]` itself, or repeating the rule at the end of the
  user message, is a likelier fix than a better model.
- **Cost is mostly re-sent code.** About 560 000 tokens for 12 tries. Repairs that send only the failing lines would
  cut tokens and time, which matters on CPU.
- **Out-of-scope questions are answered half the time** ("capital of France"). A rule that no excerpt matched (the block
  already says so) should end the turn without a model call.
