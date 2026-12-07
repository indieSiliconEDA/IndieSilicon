# ADR-020: starting Autopilot from the chat

Status: accepted (2026-12-08).

## Context
People paste a whole design request (a block, its requirements, its verification, its deliverables) into the assistant
chat. Autopilot (ADR-018) is the place that writes the files, runs lint, simulation, formal, synthesis, flow and
signoff, and repairs failures. People want to start it from the chat, but a chat must never start a run on its own:
most questions ask for a snippet or an explanation, and a run takes minutes and writes files.

## Decision
**`/autopilot <what to build>`** in the message box starts an Autopilot run with that text as the prompt. The text is
not sent to the chat model. `/autopilot` with nothing after it says what to write instead.

The run is the same one the Autopilot tab starts: the prompt, files waiting for approval (never "approve all"), and the
model of the chat tab it came from. The Autopilot tab opens to show it. A run that is already going is not replaced;
the chat says so. The webview handles the command and calls the existing `autopilot_start`; no new core operation.

## Not now
- The model suggesting a run (a tool that shows a "Run in Autopilot" button): tried and dropped to keep the chat simple.
- Guessing from keywords or message length: easy to get wrong and invisible to the person.
