# Using IndieSilicon from an MCP client

`indie mcp` runs a Model Context Protocol server on stdin/stdout. The default
`legacy` profile serves the built-in agent's tools. IndieHarness also offers
profiles for physical-design evidence and RTL debugging. The protocol details
are in ADR-011.

```
indie -C <project-dir> mcp [--profile legacy|pd|debug]
```

`-C` is the global `--dir` flag. It defaults to the current directory, and `indie` looks for
`indie.toml` there. Pass an absolute path in client configs so the server does not depend on
the client's working directory. If the project cannot be opened, the process prints the reason
on stderr and exits with status 2 without writing anything to stdout.

## Add it to Claude Code

```
claude mcp add indie -- indie mcp -C /path/to/your/project
```

On Windows use a Windows path (`-C C:\Users\you\chips\counter`). Use `--scope project` to
write it to the project's `.mcp.json` instead. Then run `/mcp` in Claude Code: `indie` should
show as connected with 21 tools. Ask: "lint the design and tell me what is wrong".

If `indie` is not on `PATH`, give the full path to the binary
(`claude mcp add indie -- C:\path\to\indie.exe mcp -C ...`).

## Other clients

Any client that launches a stdio server works. The generic JSON form used by most clients:

```json
{
  "mcpServers": {
    "indie": {
      "command": "indie",
      "args": ["mcp", "-C", "/path/to/your/project"]
    }
  }
}
```

One server serves one project. To work on several projects, register one server per project
under different names.

## IndieHarness profiles

- `pd` adds `memory_search`, `optimization_status`, and
  `optimization_compare` for the project's imported observations and recorded
  campaigns. This profile omits `run_flow`, `explore_config`, `propose_edit`,
  and `propose_config_change`. Start and authorize campaigns in Studio or with
  `indie optimize`.
- `debug` adds `design_overview`, `find_signal`, `trace_back`, `wave_find`,
  and `formal_cex`. Run `indie hierarchy` before querying structural drivers.
  For waveform queries, use a project-relative VCD or FST path.

For a physical-design client, use arguments such as
`["-C", "/path/to/your/project", "mcp", "--profile", "pd"]`.

## Tools

Tool names are exactly the built-in agent's. Adding a tool to `IndieToolHost` adds it here with
no change to the MCP server.

| Tool | Effect | What it does |
|---|---|---|
| `project_info` | read-only | Project name, top module, sim settings, source files, installed tools |
| `list_files` | read-only | List project files, optional glob |
| `read_file` | read-only | Read a text file (about 2000 lines / 20 KB per call) |
| `search` | read-only | Literal or regex search over project text files |
| `read_run` | read-only | Read an earlier lint/sim/synth run record |
| `lint` | runs tools | Verilator (or Icarus) lint; writes a run record under `runs/` |
| `simulate` | runs tools | Compile and run the testbench; writes a run record |
| `synthesize` | runs tools | Generic Yosys synthesis and cell statistics; writes a run record |
| `run_flow` | runs tools | The RTL-to-GDS flow (LibreLane, or ORFS for learning PDKs); `from`/`to`/`skip`; at most `[agent] flow_max_runs` runs (default 5) per server and `flow_timeout_s` per run (default 3600). Needs `INDIE_FLOW_PDK_ROOT` or an installed PDK |
| `explore_config` | runs tools | Runs up to 8 variants of flow settings and returns a ranked table. Off unless `[agent] explore_max_runs` is above 0; never edits `indie.toml` |
| `list_flow_steps` | read-only | The flow's steps, with the result of each in a run |
| `read_step_log` | read-only | The tail of one step's log (capped), plus known causes in plain English with settings to try |
| `compare_runs` | read-only | Metric, status and config differences between two recorded runs (`flow/latest~1` vs `flow/latest`) |
| `propose_edit` | proposes changes | Returns a unified diff as text. Never writes a file |
| `propose_config_change` | proposes changes | A diff of `indie.toml` for flow settings, checked against the engine's variable list. Never writes a file |

### How results look

- `content` is always text. When a tool also returns structured data (a run record), it is sent
  as `structuredContent` too.
- **A design that fails is not a tool error.** If lint finds errors or the testbench fails,
  the result has `isError: false`, `[FAILED]` in the text, and `ok: false` in the structured
  record. The text ends with a note saying so. `isError: true` means the tool could not run
  (a missing tool, bad configuration, bad input) or was cancelled.
- An undeclared tool name gets a JSON-RPC error (`-32602`, "Unknown tool") and never reaches
  the tool layer.
- `propose_edit` and `propose_config_change` return only the diff as text, no structured payload. **The MCP server never
  edits files.** Apply the change with your client's own file-editing tools, which run under
  that client's permission system.

### Cancellation and shutdown

`notifications/cancelled` stops the running call (a running simulator is killed) and no
response is sent for it. Closing the server's stdin cancels everything that is running and
exits, as the MCP spec asks, so a script that pipes requests in must keep stdin open until
the answers arrive. Up to 8 calls can run at once.

## Security model

- The tool list is fixed in `indie-core` and the server calls tools only through
  `call_allowlisted`. There is no tool that takes a command line, writes a file, reads outside
  the project, or touches the network.
- All paths are resolved inside the project root. Absolute paths, `..`, and symlink escapes are
  refused. `.git` and `.env*` files are never listed, read, searched or edited, and
  `propose_edit` refuses `runs/`.
- `run_flow` and `explore_config` start the flow in the project's Linux backend (Docker or WSL); a
  flow design that fails is a normal result, and every run is cancelled at its time limit.
- `lint`, `simulate` and `synthesize` run the tools the project's `indie.toml` selects, and
  create run directories under `runs/`. A testbench is code: `simulate` executes the project's
  own Verilog, so only connect a client to projects you trust, as you would before running
  `make` in them.
- stdout carries only protocol messages. Logs go to stderr, which clients usually show in their
  MCP log view.
- MCP annotations (`readOnlyHint` and so on) are sent as hints, not as enforcement.
- Your client decides which calls need your approval. Claude Code asks before using an MCP tool
  unless you allow it, for example with `claude mcp add` plus an allow rule such as
  `mcp__indie__project_info`.

## Troubleshooting

Run the server by hand and type a request:

```
indie mcp -C /path/to/project
{"jsonrpc":"2.0","id":1,"method":"tools/list"}
```

A single JSON line per response should come back; press Ctrl+D (Ctrl+Z, Enter on Windows)
to close stdin and exit. Anything that is not JSON on stdout is a bug.
Real tool runs need the tools installed; `indie doctor` lists what is available.
