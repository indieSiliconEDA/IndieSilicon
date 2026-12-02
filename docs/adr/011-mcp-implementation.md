# ADR-011: `indie-mcp` implements MCP stdio itself instead of using `rmcp`

Status: accepted (2026-11-26). Implementation: task 1C-mcp. Builds on ADR-006.

## Context
`indie mcp` must expose the `ToolHost` allowlist to external agents over stdio (ADR-006). We
checked the protocol and the Rust SDK on 2026-11-26.

**Protocol.** The current revision is `2026-07-28`. It is stateless: no `initialize` handshake,
every request carries `io.modelcontextprotocol/protocolVersion` and client capabilities in
`params._meta`, results carry `resultType: "complete"`, and servers must answer
`server/discover`. A server may be "dual-era": a request with modern `_meta` is served
statelessly, an `initialize` request selects the legacy handshake (`2025-11-25` and earlier).
Over stdio, cancellation is `notifications/cancelled` with `requestId`, and the server should not
answer a cancelled request. Messages are one JSON object per line. Today's clients (Claude Code
and others) still open with `initialize`.

**SDK.** `rmcp` (the official Rust SDK) is at 3.11 and widely used. It would bring a macro layer
and a schema generator, and we need very little of it: we already have the tool list and JSON
Schemas (`ToolSpec`), no resources, prompts, sampling, auth or HTTP transport. We also need exact
control over three behaviours the contract cares about: refusing undeclared tool names before
the host runs, cancelling the call's `CancelToken` on `notifications/cancelled` with no
response, and keeping stdout free of anything but frames. Whether and when `rmcp` 3.x
speaks the `2026-07-28` revision alongside the old handshake was not something we could confirm.

## Decision
- Implement JSON-RPC 2.0 over stdio by hand in `crates/indie-mcp` (about 350 lines, one
  dependency beyond the contract: `serde_json`). The only public entry is
  `indie_mcp::serve(host: Arc<dyn ToolHost>, reader, writer)`, so the crate is transport-agnostic
  and testable with in-memory pipes.
- Be dual-era. `initialize` is answered for `2024-11-05`, `2025-03-26`, `2025-06-18` and
  `2025-11-25` (the client's version is echoed if known, else `2025-11-25`).
  `server/discover` and per-request `_meta` are served for `2026-07-28`; `resultType` is added
  only on requests that declared a modern version. A request that declares an unknown version
  gets `-32022` with `data.supported` / `data.requested`. Requests with no `_meta` are served
  leniently (no handshake is enforced), which keeps simple clients and tests working.
- Tools: `tools/list` maps each `ToolSpec` (name, description, `inputSchema`, annotations).
  `tools/call` runs on a worker thread through `call_allowlisted` only. An undeclared name is a
  JSON-RPC `-32602` "Unknown tool" error (as the spec says for unknown tools) and the host is
  not called at all.
- Result mapping:
  - `isError` is `ToolResult::is_error`. A lint/sim/synth run that finds design problems stays
    `isError: false` (1B convention, `data.ok == false`). The tool descriptions, the server
    `instructions`, and a footer line on such results say so, so the client model does not read
    "design failed" as "tool broke".
  - `ToolResult.data` becomes `structuredContent` when it is a JSON object (older revisions
    require an object); other shapes are appended to the text. `content` always has the text.
  - `ProposesChanges` tools return text only. The diff is in the text; the full new file in
    `data` is left out. The description says the tool never writes and the client applies the
    change itself.
- Annotations are hints: `readOnlyHint` true for `ReadOnly` and `ProposesChanges`, false for
  `RunsTools`; `destructiveHint` false for all, since no tool writes project files.
- Cancellation: `notifications/cancelled` cancels the `CancelToken` of the matching in-flight
  call and no response is sent for it. Closing stdin (the spec's shutdown signal) cancels every
  running call and waits for them before `serve` returns, so piped one-shot use must keep stdin
  open until the answers arrive. At most 8 calls run at once; duplicate in-flight ids are rejected.
- stdout carries frames only. Logs go to stderr. Batches are rejected with `-32600` (removed
  from the spec in 2025-06-18). A tool panic becomes `-32603` and the server continues.

## Consequences
- We own protocol conformance. If the spec moves (tasks, subscriptions, `tools/list` caching
  with `ttlMs`), we add it here. None of these are needed for a fixed tool list.
- `server/discover` ignores pagination and caching fields; the tool list is small and fixed.
- If `rmcp` later proves to cover both eras and the cancellation behaviour, `serve` can be
  swapped without changing `indie mcp`, `ToolHost` or the tests, which drive the wire format.
- Not verified here: a real `2026-07-28` client. The modern path is tested against the spec's
  JSON examples only.
