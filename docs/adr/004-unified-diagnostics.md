# ADR-004: Unified diagnostics and run records

Status: accepted (2026-11-26)

## Decision
Every adapter converts its tool's output into `Diagnostic { severity, file, line, column,
tool, code, message }` with host paths. Every operation writes a run directory
`runs/<op>/<timestamp>/` containing the full log and `run.json`:

```json
{ "op": "sim", "ok": true, "started": "...", "duration_ms": 812,
  "tools": [{"name": "iverilog", "backend": "native", "version": "..."}],
  "commands": [["iverilog", "-g2012", "..."]],
  "diagnostics": [...], "metrics": {...} }
```

## Consequences
- One Problems panel, one CI format (`--json`), and one thing for the agent to read.
- Parsers are the most test-heavy code in the repo: each gets fixture logs.
- `runs/` is gitignored by the templates.
