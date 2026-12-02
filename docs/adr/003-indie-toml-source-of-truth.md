# ADR-003: `indie.toml` is the source of truth

Status: accepted (2026-11-26)

## Decision
A project is a directory containing `indie.toml`. All tool-native configuration (Verilator
flags, `.sby` files, Yosys scripts, LibreLane `config.json`, ORFS `config.mk`) is generated
from it into the run directory. Generated files are never the source of truth and never
hand-edited by the app.

Unknown keys are rejected (`deny_unknown_fields`) so typos fail loudly. Sections for later
phases (`[pdk]`, `[flow]`, `[tapeout]`) are optional.

## Consequences
- Projects are reviewable and diffable in git.
- No lock-in: the generated config in `runs/<op>/<ts>/` can be run by hand.
- Schema changes need a version field and migration once we have users (`[project] schema = 1`).
