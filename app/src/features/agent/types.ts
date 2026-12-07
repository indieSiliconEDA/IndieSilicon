// Types of the agent bridge. They mirror `app/src-tauri/src/agent.rs`; the fixtures in
// `fixtures/` are produced by Rust and parsed by `parse.ts` in a test (drift guard).

import type { GuideSource } from "../assistant/types.ts";

export interface AgentStatus {
  configured: boolean;
  source: "environment" | "keychain" | null;
  model: string;
  /** The OS keychain failed (as opposed to "no key stored"). */
  error?: string;
}

export interface TokenUsage {
  input_tokens?: number | null;
  output_tokens?: number | null;
  cache_creation_input_tokens?: number | null;
  cache_read_input_tokens?: number | null;
}

/** Events of one turn. The first group is `indie_agent::AgentEvent`; the last two are added
 *  by the app backend when the agent proposes a file change. */
export type AgentEvent =
  | { type: "text_delta"; text: string }
  | { type: "tool_call_started"; id: string; name: string; input: unknown }
  | { type: "tool_call_result"; id: string; name: string; output: string; is_error: boolean; data?: unknown }
  | { type: "usage"; usage: TokenUsage }
  | { type: "notice"; message: string }
  | { type: "turn_complete" }
  | { type: "cancelled" }
  | { type: "error"; message: string }
  | {
      type: "edit_proposed";
      edit_id: string;
      tool_call_id: string;
      path: string;
      rationale: string;
      unified_diff: string;
      /** The file on disk when the proposal arrived ("" for a new file). */
      original: string;
      new_content: string;
      is_new_file: boolean;
    }
  | { type: "edit_superseded"; edit_id: string }
  /** The guide excerpts given to the model for this turn (added by the app backend; shown as "Sources used"). */
  | { type: "guide_sources"; sources: GuideSource[] };

export interface AgentPayload {
  turn: number;
  /** Epoch milliseconds, taken in Rust when the event was forwarded. */
  ts_ms: number;
  event: AgentEvent;
  /** The chat tab the event belongs to (absent from old fixtures: the first tab). */
  session?: string;
}

export interface AppliedEdit {
  path: string;
  new_content: string;
}

/** What `agent_preview` returns: the exact next request (key redacted) and its context. */
export interface RequestPreview {
  request: {
    method: string;
    url: string;
    headers: Record<string, string>;
    body: unknown;
  };
  /** The `<project_context>` / `<user_actions>` text added to the message, if any. */
  context: string | null;
  history_messages: number;
}

/** One saved chat in the history list (`indie_core::chats::ChatSummary`, ADR-019). */
export interface ChatSummary {
  id: string;
  title: string;
  created_ms: number;
  updated_ms: number;
  /** The model that answered last. */
  model: string;
  /** Model messages (each turn has at least two). */
  messages: number;
}

/** A saved chat: the model conversation as `indie_agent::Message` JSON. */
export interface SavedChat {
  id: string;
  title: string;
  created_ms: number;
  updated_ms: number;
  model: string;
  messages: unknown[];
}

/** `agent_open_chat`: the chat now in the tab, or the tab that already has it open. */
export type OpenedChat = { kind: "opened"; chat: SavedChat } | { kind: "already_open"; session: string };
