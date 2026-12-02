# Diagnostics

Every tool prints errors in its own format. IndieSilicon turns each one into the same record:

| Field | Meaning |
|---|---|
| `severity` | `error`, `warning` or `info` |
| `file`, `line`, `column` | where, as a path on **your** machine (WSL and Docker paths are translated back) |
| `tool` | which tool said it |
| `code` | the tool's own code, if it has one |
| `message` | the text |

So `rtl/counter.v:16:5: error: syntax error, unexpected end` looks the same whether Verilator,
Icarus or Yosys found it. The desktop app turns these into squiggles and a Problems list, and
`indie ci annotate` turns them into pull-request annotations.

Diagnostics are saved in `run.json`. The CLI shows at most 25 per run. Tools can print a long
cascade after one mistake (one missing `;` can produce twenty errors), so fix the first one and
run again.

The parsers are tested against logs saved from real tool runs.

## A failing design is not an error in `indie`

A testbench that prints `FAIL` makes `indie sim` exit with status 1 and `ok: false` in the
record. The same goes for lint errors. Exit status 2 means `indie` could not do the job at all
(a missing tool, a broken `indie.toml`).
