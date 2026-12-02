# ADR-017: a shuttle's `wrap` returns a plan, not FlowConfig overrides

Status: accepted (2026-11-30, task 8B-shuttles). Amends the task text of 8B, which said
`wrap(project) -> FlowConfig overrides`.

## Context
Open shuttles do not only want a few LibreLane variables. Tiny Tapeout fixes the tile size, the power
grid and the pin placement inside its own `tt-support-tools` (it writes the LibreLane config and runs the
hardening). wafer.space needs its own padring and slot configuration. Reproducing either as FlowConfig
overrides would mean reimplementing their tooling, which hard rule 1 forbids, and it would drift from the
shuttle's real precheck.

## Decision
`Shuttle::wrap(project)` returns a `FlowPlan`: the list of steps to run and the tool that runs each.
- Tiny Tapeout and wafer.space: the shuttle's own harness runs as argument vectors in the Linux backend
  (rule 2), and its own precheck follows.
- IHP: `indie flow` with the project's config, then the shuttle's checks.

The gate is unchanged and is not part of the plan: the PDK-class check, the signoff gate
(`manufacturing_ready`, from the real reports) and the shuttle precheck run in that order, and
there is no override flag or environment variable. A test pins the flag set and scans the crate for
environment reads.

## Consequences
- We depend on the shuttle's tooling at a pinned commit (rule 8): `tt-support-tools`, the gf180mcu precheck.
  Their versions of the PDK can differ from the engine image's (see docs/status/8B-shuttles.md).
- Running the real harness needs network for its own `git clone`, a tarball, `pip` and LibreLane's PDK
  download. None sends project data. This goes beyond "the shuttle-info feed is the only network use" and
  must be accepted by the user before a real shuttle run is documented as supported.
- Shuttle facts we could not confirm are data marked `confirmed: false` and shown as "NOT CONFIRMED" in the checklist.
