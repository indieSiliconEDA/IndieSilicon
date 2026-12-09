# ADR-021: Tiny Tapeout export in one click

Status: accepted (2026-12-09). Builds on ADR-017 (a shuttle's `wrap` is a plan).

## Context
`indie tapeout tinytapeout` (8B) needs a project in Tiny Tapeout's shape: an `info.yaml`, a top module
`tt_um_*` with TT's fixed pins (`ui_in[7:0]`, `uo_out[7:0]`, `uio_in/out/oe[7:0]`, `ena`, `clk`, `rst_n`),
and a git repository with a commit and a remote (TT's tool records both). Only projects made from the
`tt_*` templates have that. A design made in the app (`bcd_counter`, ports of its own) cannot be
exported without hand work, and the app has no Tiny Tapeout button at all.

## Decision
One button, **Export to Tiny Tapeout** (Analyze stage, Fab PDKs that Tiny Tapeout supports only), does
two things, both also on the CLI (rule 3):

1. **Prepare** (`indie tapeout tinytapeout --prepare`): when the project is not in TT's shape yet, it
   proposes the files, shown as diffs the person approves (rule 4), never written silently:
   - `src/tt_um_<owner>_<top>.v`: a wrapper that instantiates the design. Ports come from Yosys
     (`write_json` of the schematic step, rule 1), not from parsing Verilog ourselves. Mapping:
     `[constraints] clock_port` to `clk`; a 1-bit reset named `rst`/`reset` (inverted) or
     `rst_n`/`reset_n`/`rstn`/`resetn`/`nrst` (as is) to `rst_n`; the other inputs in port order onto
     `ui_in`, then `uio_in`; outputs onto `uo_out`, then `uio_out` with `uio_oe` set; everything unused
     tied to 0 and listed in the template's `_unused` wire. Refused, with the reason: an `inout`; more
     than 8+8 inputs or outputs together; an input other than the clock that clocks flip-flops (TT has
     one clock).
   - `info.yaml` from the template, filled: title, author (`git config user.name`, else the template's
     placeholder), clock in Hz from `clock_period_ns`, 1x1 tile, `top_module`, `source_files` = the
     wrapper plus only the files of the modules under the top (`../rtl/...`, relative to `src/`, as
     `tt_tool` resolves them), and the pinout names.
   - `src/config.json`, `docs/info.md`, `LICENSE` (Apache-2.0) from the template when missing.
   - `indie.toml`: `[project] top` becomes the wrapper (TT's tool requires `top_module` = the top) and
     `src/**/*.v` joins `[sources] rtl`. The approval text says that this changes the top for lint,
     synthesis and the normal flow too.
   - `.gitignore` gains `runs/`, `tt/`, `.indie/`, `tt_submission/` before anything is committed.
   The `<owner>` part comes from the GitHub remote URL (TT names must be unique across a shuttle).
2. **Git** (after approval): `git init` when there is no repository, `git add -A`, one commit, and
   `git remote add origin <url>` with the https GitHub URL the person typed once. Every command is an
   argument vector (rule 2). With no git identity configured it stops and says how to set one; it never
   invents one. Nothing is pushed: pushing and submitting stay manual, from the package's checklist.
3. **Export**: the existing pipeline (harness, signoff gate, TT precheck, package zip). There is still no
   override of the gate (ADR-017). It runs as a cancellable run (rule 6) in the dock like the other runs.

The machine side of the pipeline (`BackendEnv`: run in the Linux backend, PDK root, `indie flow` for
IHP) moves from `indie-cli` into `indie-core::tapeout` so the app and the CLI share it.

TT's own LibreLane fetches the PDK version it pins into the PDK root; the default is the managed PDK
store (writable, inside the engine), not the project folder, which may be synced by OneDrive.

## Consequences
- A first export needs the network (TT's tool clone, its Python packages, its PDK version); the button
  says so before it starts. None of it sends project data.
- `[project] top` changes to the wrapper; the original design stays as it is under `rtl/` and its
  testbench still runs (`[sim] top` is not touched).
- Learning PDKs never see the button (rule 5); a test checks it is not rendered.
