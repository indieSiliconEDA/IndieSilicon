# ADR-006: The MCP server exposes the same allowlist as the built-in agent

Status: accepted (2026-11-26). Implementation: task 1C-mcp.

## Context
Developers already work with external agents (Claude Code and other MCP clients). We want those
agents to drive IndieSilicon (lint, simulate, read runs) without a second, weaker security model
and without a second implementation of every tool.

## Decision
- There is one tool contract: `indie_toolhost::ToolHost`. There is one implementation of it:
  `indie_core::toolhost::IndieToolHost`.
- The built-in agent (`indie-agent`) and the MCP server (`indie-mcp`) are both clients of the same
  host. Both invoke tools only through `indie_toolhost::call_allowlisted`, which refuses
  undeclared names before the host runs.
- No tool writes files. Effects are `ReadOnly`, `RunsTools` (may create `runs/` directories) and
  `ProposesChanges` (returns a `ProposedEdit`). The built-in clients apply edits only after a
  human approves (`edit::apply_edit`, which refuses stale proposals). The MCP server returns
  diffs as text and never applies them. The external agent edits files under its own
  permission system.
- Adding a capability means adding a tool to `IndieToolHost`. Both clients pick it up with no
  client changes.

## Consequences
- MCP clients and the built-in agent can never diverge in what they're allowed to do.
- The contract crate is frozen. Changing `ToolSpec`/`ToolResult`/`ToolHost` requires a contracts
  task, because every client depends on it.
- Path containment (`paths::resolve_within_root`) is shared. It's hardened beyond FPGA Pilot's
  version: for new files it canonicalizes the deepest existing ancestor, so a symlinked
  directory can't be used to write outside the project.
