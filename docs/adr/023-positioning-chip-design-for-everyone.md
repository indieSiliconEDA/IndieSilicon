# ADR 023: Positioning: "Chip design for everyone"

Status: accepted, 2026-12-09

## Context

Until now the product described itself as "developer first" (ROADMAP, CLAUDE.md, README), with a
banner line "The VLSI suite for every engineer." That wording narrows the audience to people who are
already engineers and comfortable with git and a terminal. The owner's decision is that anyone who
wants to design chips should be able to do so with IndieSilicon: students, self-taught makers, FPGA
hobbyists, software developers who are curious, researchers, and small teams.

## Decision

1. **The motto is "Chip design for everyone."** It is the banner and social-card line, the website
   tagline and hero, and the first sentence people see in the README, the docs and the app's About box.
2. **What "everyone" means here.** Nobody is turned away by cost, licence, account or hardware:
   free, Apache-2.0, no account, no telemetry, runs on a laptop (Windows first). Nobody is turned away
   by not knowing the tools: one project file, one diagnostic format, a staged desktop app, an AI
   guide (local or cloud, opt-in) and learning PDKs to practise on. Experts keep the CLI, `--json`,
   CI and MCP.
3. **The engineering rules do not change.** The core stays a scriptable Rust library and the app is a
   thin client (hard rule 3). "Developer first" stops being the positioning; it survives only as the
   architecture principle "the core is scriptable" (ROADMAP section 1).
4. **What the motto must never claim.** It promises access, not outcomes.
   - Do not say or imply that anyone can get a chip manufactured. Only Fab PDKs, a clean
     `indie signoff` and a passed shuttle precheck lead to a submission (hard rule 5 is unchanged:
     Learning PDKs never show tapeout or "manufacturing-ready" UI).
   - Do not claim advanced nodes, commercial-suite parity or support for platforms that were not tested.
   - Do not call the AI a replacement for understanding; it explains and proposes, the user approves.

## Writing rules for copy

- Lead with the motto, then the plain description: "IndieSilicon takes Verilog from a text file to a
  chip layout with free, open tools."
- Write for someone who knows some programming and little or no chip design. Explain a term the first
  time ("RTL, the code that describes the chip"). Tool names come after the idea, not before.
- Keep the honesty lines (preview status, unsigned installer, Learning PDKs not manufacturable).
- Replace "developer-first", "for engineers" and "VLSI suite" wherever they describe the audience.

## Consequences

- Banner, social card, website, README, docs, About dialog and package descriptions were updated in
  one pass (2026-12-09). New copy follows the rules above.
- Onboarding work (templates, tutorials, the learning banner, the AI guide) is the proof of the
  motto and is prioritised over expert-only features when the two compete for time. Expert features
  go to the CLI (see the "keep the UI simple" rule).
- Agent system prompts were not changed. They already pair with learning mode; revisit if user
  testing shows beginners getting jargon.
