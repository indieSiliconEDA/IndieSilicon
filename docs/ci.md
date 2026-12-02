# indie in CI (GitHub Actions)

The composite action in `action/` runs `indie` commands on your project and shows the
diagnostics as annotations on the pull request, plus a table in the job summary.

## Copy-paste example

```yaml
# .github/workflows/chip.yml
name: Chip
on: [push, pull_request]

jobs:
  verify:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: indiesilicon/indiesilicon/action@main   # pin a commit or tag in real use
        with:
          commands: lint sim test
          tools: apt
```

Use the repository path that actually hosts the action. The action builds `indie` from its own
checkout, so the ref you pick (`@<tag>` or `@<sha>`) decides which indie runs.

## Inputs

| Input | Default | Meaning |
|---|---|---|
| `commands` | `lint sim` | `indie` commands, separated by spaces: `lint sim test formal equiv synth`. To pass options, write one command per line (see below). |
| `version` | `source` | `source` builds indie from the action's checkout (cached with `Swatinem/rust-cache`). No other value works yet: no indie release binaries are published. |
| `tools` | `apt` | `apt`, `oss-cad-suite`, `none` (see the table below). `engine-image` is accepted by the design but **not usable yet**. |
| `working-directory` | `.` | Folder with `indie.toml`, relative to the workspace. |

Outputs: `ok` (`true` or `false`) and `annotations` (how many were emitted).

Commands with options, one per line (each line is split on spaces; there is no shell and no
quoting):

```yaml
        with:
          commands: |
            lint
            sim --coverage
            formal --mode bmc --depth 20
          tools: oss-cad-suite
```

## Which `tools` value for which commands

| `tools` | Installs | Works for | Notes |
|---|---|---|---|
| `apt` | Icarus Verilog, Verilator, Yosys and make from Ubuntu; cocotb and pytest in a venv when `commands` mentions `test` | `lint`, `sim`, `synth`, `test` | Ubuntu has no SymbiYosys or EQY, so `formal` and `equiv` fail. Ubuntu's Verilator can be older than the version you develop with. |
| `oss-cad-suite` | `indie setup`: the pinned OSS CAD Suite release (2026-11-26, SHA-256 checked), cached between runs | `lint`, `sim`, `synth`, `formal`, `equiv`, and `test` (cocotb is pip-installed) | About 2 GiB installed, a 580 MiB first download. `indie equiv` needs `make`, `bash`, `grep`, `awk`, which Linux runners have. The cache key names the release; update it in `action/action.yml` when `crates/indie-setup/bundles.toml` moves. |
| `none` | nothing | whatever the runner already has | For self-hosted runners with the tools installed. |
| `engine-image` | not usable yet | none | The engine image (task 9B, ADR-012) has been written but never built or published, and the Docker backend has no default image (set `INDIE_DOCKER_IMAGE`). The action fails with a message if you ask for it. |

PDK-based flows (`indie pdk`, place and route, signoff) are outside this action's scope for now.

## What you see

For every diagnostic in a run record the action prints a workflow command, errors first, at
most 50 per job:

```
::error file=rtl/counter.v,line=16,col=5,title=indie lint (verilator)::syntax error, unexpected end
```

- Paths are made relative to the repository (`GITHUB_WORKSPACE`), so GitHub can attach the
  annotation to the changed file. A diagnostic outside the repository keeps its path in the
  message instead.
- A failed run with no error diagnostic (a testbench that printed `FAIL`, a missing tool) gets one
  `::error` carrying the run summary.
- Escaping follows GitHub's rules: `%`, `\r`, `\n` in messages; also `:` and `,` in properties
  such as file and title.
- GitHub shows only the first few annotations per step. The full list is in each run's
  `run.json` (`runs/<op>/<timestamp>/`), which is not uploaded automatically. Add an
  `actions/upload-artifact` step for `runs/` if you want it.
- The job summary has one row per command: result, errors, warnings, time, summary line.

## Exit codes

The step fails if any command exits non-zero. Annotations and the summary are written either
way, after all commands have run (a failing `lint` does not skip `sim`).

## The helper command

`indie ci annotate` is a hidden command the action uses; you can call it yourself:

```
indie --json lint > lint.json || true
indie ci annotate --root "$GITHUB_WORKSPACE" lint.json
```

It accepts `run.json` files or saved `indie --json` output, appends to `$GITHUB_STEP_SUMMARY`
(or `--summary FILE`), and exits 0 whenever the inputs were readable, whether or not the runs
passed. `--max N` changes the annotation cap. With the global `--json` it prints a result
object instead of workflow commands.

## Testing the action

`.github/workflows/action-test.yml` runs the action on a generated counter project (must pass)
and on a copy with a seeded syntax error (the action must fail, report `ok=false` and emit
annotations). It runs on pull requests that touch `action/`.

## Signoff gate and report

`indie signoff [RUN_DIR] --pdk NAME` judges a flow run (LibreLane layout) and can gate a job:

```
indie signoff --require-ready --report signoff.html     # Fab PDKs
indie signoff --require clean --report signoff.html     # Learning PDKs
```

| flag | exits 0 when | Learning PDK |
|---|---|---|
| (none), `--require-ready` | every required check passes on a PDK that can be manufactured | always exits 1, with a message that points at `--require clean` |
| `--require clean` | every required check passes (DRC, LVS, STA at all corners, antenna, max slew/cap/fanout; none failed) | can exit 0; it makes no claim about the PDK |

A check that did not run or whose report is missing never counts as a pass, under either flag.
`--json` adds a `gate` object (`pass`, `message`) and sets `ok` to the gate result.

`--report PATH` writes one self-contained HTML file (inline CSS, no scripts, no external
assets): design, PDK and class, run metadata, tool versions when the run records them, every
check with its top issues, and the layout render when the run already holds a PNG. Use the
browser's "Save as PDF" for a PDF. A Learning PDK report carries "Predictive PDK, not
manufacturable" and never shows a manufacturing verdict. Upload it with `actions/upload-artifact`.
