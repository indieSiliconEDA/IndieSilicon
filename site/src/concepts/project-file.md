# The project file

A project is a folder with a file called `indie.toml` in it. Everything `indie` runs is
configured from that file. Tool-specific files (a LibreLane `config.json`, a SymbiYosys
`.sby` file, a Yosys script) are **generated** from it into the run folder. You can read them
and run them by hand, but you do not edit them: change `indie.toml` instead.

Unknown keys are errors, so a typo fails loudly instead of being ignored.

A new project's `indie.toml` ends with every other section as a commented sample, so you can
see what is possible without looking it up. Remove the `# ` to use one. When you change a
setting from the app or with `indie` (the PDK, the clock, the assistant's model, a flow
variable), the matching sample is uncommented in place; the sample lines you did not set stay
commented.

A small example (the `counter` template):

```toml
[project]
name = "my_counter"
top = "counter"            # the top module of the design

[sources]
rtl = ["rtl/**/*.v", "rtl/**/*.sv"]

[sim]
simulator = "icarus"       # or "verilator"
testbench = ["tb/**/*.v"]
top = "tb_counter"         # the top module of the testbench

[lint]
tool = "auto"              # verilator if available, else icarus

[backends]
# verilator = "wsl"        # per-tool backend: auto, native, wsl, docker
# [backends.wsl]
# mirror = "auto"          # indie flow on WSL: auto, always, never (see Backends)
```

## Sections

| Section | What it holds |
|---|---|
| `[project]` | `name`, `top` (design top module) |
| `[sources]` | `rtl` globs, `include_dirs`, `defines` |
| `[sim]` | simulator, testbench globs, testbench `top`, `timeout_s`, `coverage` |
| `[lint]` | `tool` (`auto`, Verilator or Icarus), `extra_args` |
| `[synth]` | `slang = true` to use the yosys-slang frontend for SystemVerilog |
| `[formal]` | SymbiYosys `mode`, `depth`, `engine`, `timeout_s` |
| `[equiv]` | EQY `gate`, `strategy`, `timeout_s`, `depth` |
| `[backends]` | which backend each tool uses; `[backends.docker]` for the image, mounts and environment |
| `[pdk]` | `name` (for example `sky130A`) and `std_cell_lib` |
| `[constraints]` | `clock_port`, `clock_period_ns`, `io_delay_fraction` |
| `[flow]` | `engine` (`librelane` or `orfs`) and `[flow.config]`, the engine's own variables |
| `[tapeout]` | the shuttle you target |
| `[agent]` | AI agent limits (`model`, `max_iterations`, `flow_max_runs`, `flow_timeout_s`, `explore_max_runs`, `guide`) |

`indie flow vars` lists the variables you may put in `[flow.config]`, with a description and
a type for each. `indie flow vars --set FP_CORE_UTIL=40` edits the file and keeps your
comments.

`[constraints]` describes one clock. A design with more clocks, such as an asynchronous FIFO,
needs its own SDC file. With the `orfs` engine, set `SDC_FILE = "constraints/top.sdc"` in
`[flow.config]`: a path relative to the project works, and indie gives the flow its Linux
path. With `librelane`, set `PNR_SDC_FILE` and `SIGNOFF_SDC_FILE` to `"dir::constraints/top.sdc"`.

## Source of truth

Because the project is plain text, it works with git. There is no hidden state. Run folders
(`runs/`) are output, and `indie new` writes a `.gitignore` that keeps them out of git. You can
delete them at any time.
