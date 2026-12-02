# ADR-001: Rust core library with thin clients

Status: accepted (2026-11-26)

## Context
The v1 roadmap put all logic in a Python daemon inside a WSL distro, with a Tauri GUI talking
to it over JSON-RPC. That made the GUI the only real client, tied the product to Windows+WSL,
and meant a CLI, CI usage and an MCP server would each need their own path to the logic.

Survey (ROADMAP §2) showed that the front-end tools run natively on all three OSes via OSS CAD
Suite, so a Linux-resident daemon is not needed for most of the work.

## Decision
All operations (doctor, lint, sim, formal, synth, flow, signoff) are implemented once, in the
Rust crate `indie-core`. Clients are thin:
- `indie` CLI (clap), with `--json` on every command
- Tauri desktop app, linking `indie-core` in-process
- `indie mcp`, an MCP stdio server in the same binary

The only non-Rust runtime component is a small Python shim run inside the Linux backend to
drive LibreLane's Python API (Phase 6).

## Consequences
- One implementation per operation; the CLI is always at parity with the GUI.
- Reuses FPGA Pilot's Rust agent code directly.
- The core must stay free of UI and OS assumptions; OS specifics live in `indie-exec`.
