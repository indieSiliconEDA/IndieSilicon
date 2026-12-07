# ADR-019: assistant chats are saved in the project

Status: accepted (2026-12-08).

## Context
Assistant chats lived only in memory: closing a tab, pressing Clear or quitting the app lost them. People want to look
back at an earlier chat, continue it, and delete the ones they no longer want. A chat holds file contents, run logs and
tool output from the project, so it belongs with the project and must not end up in git or anywhere else by accident.

## Decision
- **Where.** One JSON file per chat in `<project>/.indie/chats/<id>.json`. The folder gets a `.gitignore` containing
  `*` when it is first created, so chats are never committed by accident (rule 7). Deleting the project folder deletes
  its chats.
- **What.** `{version, id, title, created_ms, updated_ms, model, messages}`. `messages` is the model conversation
  exactly as the orchestrator keeps it (`indie_agent::Message`), so a reopened chat continues with the model's full
  memory. The title is the first line of the first user message. Request headers, keys and previews are never stored.
  The panel rebuilds what it shows (messages, finished tool cards, past edit proposals as history without Apply) from
  `messages`; there is no second, UI-only copy that could disagree.
- **When.** Rust is the only writer. A chat is written after each turn that completes; a cancelled or failed turn
  leaves no trace in the history (as before), so a saved chat never has a tool call without its result. Writes go to a
  temporary file that is then renamed.
- **Ids.** `chat-<unix ms>-<4 hex>`, made in Rust when a tab's first turn completes. Tab ids (`main`, `chat-2`) restart
  every launch and are never used as file names. Every id from the webview or the CLI is checked against that pattern
  before a path is built. Clear and a project switch start a new id; the old chat stays in history.
- **Operations.** `indie_core::chats` (`list`, `load`, `save`, `delete`) holds the store; it keeps `messages` as JSON so
  core does not depend on `indie-agent`. The CLI has `indie chats list|show|delete` with `--json` (rule 3). The app
  opens a saved chat in a new tab (`agent_open_chat`), which loads its messages into that tab's conversation and keeps
  writing to the same file. Deleting a chat that is open in a tab unbinds it, so the tab does not write it again.

## Not now
Reopening tabs on start-up, search, rename and export.
