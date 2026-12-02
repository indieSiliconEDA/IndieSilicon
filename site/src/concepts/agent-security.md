# The agent and MCP security model

IndieSilicon has an AI agent. You can use it three ways: `indie ask "<question>"` in the
terminal, the assistant panel in the desktop app, or from an outside agent such as Claude Code
through the MCP server (`indie mcp`). All three go through the same tool layer, so they have the
same limits.

The short version: **the agent cannot run a shell, cannot write a file without your approval,
and cannot read outside your project.**

## The allowlist

The agent does not get a terminal. It gets a fixed list of tools (21 today). Each one is a
function in `indie-core` with a name and a fixed set of inputs. No tool takes a command line.

| Kind | Tools |
|---|---|
| Read-only | `project_info`, `list_files`, `read_file`, `search`, `read_run`, `list_signals`, `read_waveform`, `read_coverage`, `list_flow_steps`, `read_step_log`, `compare_runs` |
| Runs tools | `lint`, `simulate`, `synthesize`, `run_tests`, `run_formal`, `check_equivalence`, `run_flow`, `explore_config` |
| Proposes changes | `propose_edit`, `propose_config_change` |

Each tool is described in [Using indie from an MCP client](../mcp.md). The tool list lives in one place in the code. A tool name that
is not on the list is refused before anything runs (JSON-RPC error `-32602`, "Unknown tool").

## Every file write is a proposal you approve

`propose_edit` and `propose_config_change` return a diff as text. They never write a file.

- In `indie ask`, each proposed edit is shown as a diff and you are asked `Apply? [y/N]`. There is
  no `--yes` flag.
- In the desktop app, the edit is shown as a side-by-side diff with Apply and Reject buttons.
  The page can only say "apply edit 3". It cannot submit text of its own. If the file changed on
  disk after the proposal, the apply is refused and the agent has to propose again.
- Through MCP, the server never edits files at all. The outside client applies the diff with its
  own file tools, under its own permission system.

## Paths stay inside the project

All paths are resolved against the project root. Absolute paths, `..` and symlinks that lead
outside are refused. `.git` and `.env*` files are never listed, read, searched or edited. The
agent cannot propose edits to `runs/`.

## What running a tool means

`lint`, `simulate` and `synthesize` run the tools your `indie.toml` selects. A simulation runs
**your testbench**, which is code. So only connect an agent to a project you trust, as you would
before running `make` in it.

`run_flow` has limits: at most `[agent] flow_max_runs` runs per session (default 5) and
`flow_timeout_s` seconds per run (default 3600). `explore_config`, which tries several settings
one after another, is off unless you set `[agent] explore_max_runs` above 0. It never edits
`indie.toml`.

Every long-running tool can be cancelled, and cancelling kills the tool's whole process tree.

## Keys and privacy

- The Anthropic API key comes from your OS keychain (`indie auth login`) or the
  `ANTHROPIC_API_KEY` environment variable. It is never written to the project or to a log. The
  desktop app keeps it in its Rust side and the page can never read it back.
- `indie ask --dry-run "<question>"` prints the exact request that would be sent, with the key
  replaced by `<redacted>`, and sends nothing. It needs no key.
- The agent sends your question, tool results and file contents it reads to the model provider.
  Do not point it at a project with secrets in it.

## MCP specifics

- `stdout` carries only protocol messages. Logs go to `stderr`.
- MCP annotations such as `readOnlyHint` are hints. They are not enforcement.
- Your MCP client decides which calls need your approval. Claude Code asks before using an MCP
  tool unless you allow it.

## What was and was not tested

The allowlist, path checks, approval flow and MCP server are covered by automated tests. The
agent tools for the flow were run end to end only with a **scripted** agent (no model). A
real call to the Anthropic API has not been made by the authors, so the quality of the agent's
answers is not verified here. See [tutorial 4](../tutorials/04-fixing-timing.md).
