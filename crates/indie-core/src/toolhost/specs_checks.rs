//! Tool specs (names, effects, descriptions and input schemas) for the verification and
//! waveform tools. Descriptions are written for the model.

use indie_toolhost::{Effect, ToolSpec};
use serde_json::json;

use super::{object_schema, spec};

/// `run_tests`, `run_formal`, `check_equivalence`.
pub(super) fn check_specs() -> Vec<ToolSpec> {
    vec![
        spec(
            "run_tests",
            Effect::RunsTools,
            "Run the project's cocotb (Python) tests with the simulator from [test] in indie.toml \
             and report one PASS/FAIL/SKIP line per test: for failures the assertion message, the \
             file:line in the test, and the simulation time at which it failed. Pass `names` \
             (a test name like 'counts_up_when_enabled' or 'test_counter.counts_up_when_enabled') \
             to run only those, and `seed` to reproduce a random run (the output prints the seed \
             used). A failing test is a normal result, not a tool error. If the project has \
             `waves = true` under [test], the output names a waveform file: pass it as `path` to \
             `read_waveform` with the failure time to see the signals. Needs cocotb in the Python \
             set by [test] python or INDIE_PYTHON. Creates a run record under runs/test/.",
            object_schema(
                json!({
                    "names": {"type": "array", "maxItems": 50, "items": {"type": "string", "minLength": 1, "maxLength": 200}, "description": "Tests to run; omit to run all of them."},
                    "seed": {"type": "integer", "minimum": 0, "description": "Fixes cocotb's random seed to reproduce a run."},
                }),
                &[],
            ),
        ),
        spec(
            "run_formal",
            Effect::RunsTools,
            "Run formal verification with SymbiYosys on the project's assert/assume/cover \
             properties (written inside `ifdef FORMAL` blocks) and report each task's verdict \
             (PASS, FAIL, UNKNOWN, TIMEOUT, ERROR): for a failing assertion the file:line:column \
             and the step at which it fails, and the path of a counterexample trace .vcd that \
             `read_waveform` can show (pass it as `path`). Tasks: `bmc` (bounded check), `prove` \
             (unbounded proof by induction) and `cover` (find traces reaching each cover \
             statement). With no input it runs what [formal] in indie.toml says (default: bmc, \
             depth 20). Property failures are normal results, not tool errors. Creates a run \
             record under runs/formal/ and can take minutes on large designs.",
            object_schema(
                json!({
                    "modes": {"type": "array", "minItems": 1, "maxItems": 3, "items": {"type": "string", "enum": ["bmc", "prove", "cover"]}, "description": "Tasks to run instead of [formal] mode."},
                    "depth": {"type": "integer", "minimum": 1, "maximum": 10000, "description": "Steps to check (bmc/cover) or induction length (prove)."},
                    "engine": {"type": "string", "maxLength": 80, "description": "SymbiYosys engine words, e.g. 'smtbmc yices', 'smtbmc z3' or 'abc pdr'."},
                }),
                &[],
            ),
        ),
        spec(
            "check_equivalence",
            Effect::RunsTools,
            "Check with EQY that the RTL and its synthesized netlist are logically equivalent. \
             Runs synthesis first if there is no up-to-date netlist (the netlist is read from the \
             latest `synthesize` run, or from [equiv] gate in indie.toml). Reports the verdict \
             (EQUIVALENT or NOT EQUIVALENT), the per-partition results (module.signal names) and \
             counterexample files for partitions that differ. A mismatch is a normal result, not \
             a tool error. Takes no input. Creates run records under runs/equiv/ (and \
             runs/synth/ if it had to synthesize). On Windows it needs make, bash, grep and awk \
             on PATH; the error says so if they are missing.",
            object_schema(json!({}), &[]),
        ),
    ]
}

/// `list_signals`, `read_waveform`, `read_coverage`.
pub(super) fn read_specs() -> Vec<ToolSpec> {
    vec![
        spec(
            "list_signals",
            Effect::ReadOnly,
            "List the signals recorded in a waveform file (VCD or FST) with their hierarchical \
             names, widths and types, plus the file's timescale and the time range in which \
             anything changes. Choose the waveform with `op` (the kind of run: 'sim' by default, \
             'test' for cocotb, 'formal' for a counterexample trace) and optionally `run_id`, or \
             with `path` to a .vcd/.fst file in the project. `filter` is a case-insensitive \
             substring, or a glob with * and ? (e.g. '*.count'). It matches the whole \
             hierarchical name, module names included, so 'count' also matches \
             'counter.clk'; use '*.count' for a signal named count. Use it to learn exact signal \
             names before `read_waveform`. It only reads.",
            object_schema(
                json!({
                    "op": {"type": "string", "pattern": "^[A-Za-z0-9_-]+$", "description": "Run kind whose latest waveform to use: 'sim' (default), 'test', 'formal'."},
                    "run_id": {"type": "string", "pattern": "^[A-Za-z0-9_-]+$", "description": "A specific run directory name; omit for the latest run of `op`."},
                    "path": {"type": "string", "description": "Project-relative path to a .vcd or .fst file, instead of op/run_id."},
                    "filter": {"type": "string", "maxLength": 200, "description": "Substring or glob on the hierarchical signal name."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 500, "description": "Maximum signals to list (default 100)."},
                }),
                &[],
            ),
        ),
        spec(
            "read_waveform",
            Effect::ReadOnly,
            "Show how chosen signals change over a time window of a waveform file, as a compact \
             table: one row per time at which any selected signal changes ('.' means unchanged), \
             preceded by each signal's value when the window starts. Use it to see what the \
             design actually did around a failure: take the failure time from `run_tests`, \
             `simulate` or `run_formal` output, pick a window around it (e.g. from '40ns' to \
             '80ns') and the signals involved. `signals` are hierarchical names from \
             `list_signals` ('*' and '?' wildcards allowed). Times need a unit (fs, ps, ns, us, \
             ms, s). Rows are capped (`max_rows`, default 40) and the output says so when cut. \
             Choose the waveform as in `list_signals`. It only reads.",
            object_schema(
                json!({
                    "signals": {"type": "array", "minItems": 1, "maxItems": 32, "items": {"type": "string", "minLength": 1, "maxLength": 300}, "description": "Signal names or globs, e.g. ['tb_counter.count', 'tb_counter.en']."},
                    "from": {"type": "string", "description": "Window start with a unit, e.g. '40ns'. Default: start of the file."},
                    "to": {"type": "string", "description": "Window end with a unit, e.g. '80ns'. Default: end of the file."},
                    "max_rows": {"type": "integer", "minimum": 1, "maximum": 200, "description": "Maximum table rows (default 40)."},
                    "radix": {"type": "string", "enum": ["auto", "bin", "hex", "dec"], "description": "How to print multi-bit values (default auto: hex, or binary if any bit is x/z)."},
                    "op": {"type": "string", "pattern": "^[A-Za-z0-9_-]+$", "description": "Run kind whose latest waveform to use: 'sim' (default), 'test', 'formal'."},
                    "run_id": {"type": "string", "pattern": "^[A-Za-z0-9_-]+$", "description": "A specific run directory name; omit for the latest run of `op`."},
                    "path": {"type": "string", "description": "Project-relative path to a .vcd or .fst file, instead of op/run_id."},
                }),
                &["signals"],
            ),
        ),
        spec(
            "read_coverage",
            Effect::ReadOnly,
            "Read the line coverage of a simulation run made with `simulate` and coverage=true: \
             the overall percentage and one line per design file (hit/instrumented lines). Pass \
             `file` (a project-relative RTL path) to get that file's uncovered lines, with their \
             source text, to decide what a test should exercise. Testbench files are excluded. \
             Without `run_id` it uses the latest 'sim' run; if that run has no coverage data it \
             says how to produce it. It only reads.",
            object_schema(
                json!({
                    "file": {"type": "string", "description": "Project-relative path of one design file, e.g. 'rtl/counter.v'. Omit for the per-file summary."},
                    "max_lines": {"type": "integer", "minimum": 1, "maximum": 200, "description": "Uncovered source lines to print for `file` (default 40)."},
                    "op": {"type": "string", "pattern": "^[A-Za-z0-9_-]+$", "description": "Run kind (default 'sim')."},
                    "run_id": {"type": "string", "pattern": "^[A-Za-z0-9_-]+$", "description": "A specific run directory name; omit for the latest."},
                }),
                &[],
            ),
        ),
    ]
}
