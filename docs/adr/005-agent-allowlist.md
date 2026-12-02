# ADR-005: The agent acts only through an allowlisted tool layer

Status: accepted (2026-11-26). Implementation: Phase 1.

## Context
FPGA Pilot (same author, Apache-2.0) already implements and tests this design: a provider
trait, a Claude provider with BYOK keys in the OS keychain, and an orchestrator that checks
every model-requested tool name against the adapter's allowlist before running anything, plus
path containment for file reads. See FPGA_AI_Agent `docs/tool-access-scoping.md`.

## Decision
Port that design into `indie-agent`:
- The agent's tools are a fixed list of `indie-core` operations (project_info, list_files,
  read_file, lint, simulate, synthesize, read_run, propose_edit, ...). No tool takes a command
  string.
- The orchestrator refuses any tool name not in the allowlist, before execution.
- Paths are resolved inside the project root; absolute paths, `..` and symlink escapes fail.
- `propose_edit` returns a diff. Applying it is a separate, human action in the client.
- `indie mcp` exposes the same allowlist to external agents (ADR-006, Phase 1).

## Consequences
- The agent can't do everything a human can. That's the point. New capabilities are added as
  new allowlisted tools with tests.
- The human-facing terminal (Phase 2) is a separate module the agent cannot reach.
