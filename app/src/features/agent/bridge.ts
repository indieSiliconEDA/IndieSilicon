// The agent feature's Tauri bridge. It lives inside the feature (not in `ipc/bridge.ts`, which
// belongs to the shell) and follows the same rules: UI code never calls `invoke` directly,
// every response is validated, and tests swap the implementation with `setAgentBridge`.
//
// The API key never appears here. Rust reads it; the webview only learns whether one exists.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import { parseAgentPayload, parseAgentStatus, parseApplied, parseChats, parseOpenedChat, parsePreview } from "./parse.ts";
import type { ModelChoice } from "../assistant/types.ts";
import type { AgentPayload, AgentStatus, AppliedEdit, ChatSummary, OpenedChat, RequestPreview } from "./types.ts";

export const AGENT_EVENT = "indie:agent-event";

/** Every call names its chat tab (`session`); each tab is its own conversation in Rust. */
export interface AgentBridge {
  status(root: string | null, session: string): Promise<AgentStatus>;
  /** Starts a turn; resolves with its id. The answer streams through `onEvent`. */
  send(root: string, message: string, session: string): Promise<number>;
  cancel(session: string): Promise<boolean>;
  /** Ends the conversation. Resolves with the lowest turn id the new one can use. */
  reset(session: string): Promise<number>;
  /** The exact request the next message would send, with the key redacted. */
  preview(root: string, message: string, session: string): Promise<RequestPreview>;
  applyEdit(editId: string, session: string): Promise<AppliedEdit>;
  rejectEdit(editId: string, session: string): Promise<void>;
  /** The tab's own model; null follows the project's or the app-wide choice. */
  setModel(session: string, choice: ModelChoice | null): Promise<void>;
  /** Stops and forgets a tab's conversation. */
  close(session: string): Promise<void>;
  /** The project's saved chats, newest first (ADR-019). */
  chats(root: string): Promise<ChatSummary[]>;
  /** Continues saved chat `id` in tab `session` (or names the tab that already has it). */
  openChat(root: string, session: string, id: string): Promise<OpenedChat>;
  deleteChat(root: string, id: string): Promise<void>;
  onEvent(cb: (payload: AgentPayload) => void): Promise<() => void>;
}

async function call<T>(cmd: string, args: Record<string, unknown>, parse: (v: unknown) => T): Promise<T> {
  let raw: unknown;
  try {
    raw = await invoke(cmd, args);
  } catch (e) {
    // Tauri rejects with the string the Rust command returned.
    throw new Error(e instanceof Error ? e.message : String(e));
  }
  return parse(raw);
}

export const tauriAgentBridge: AgentBridge = {
  status: (root, session) => call("agent_status", { root, session }, parseAgentStatus),
  send: (root, message, session) =>
    call("agent_send", { root, message, session }, (v) => {
      if (typeof v !== "number") throw new Error("agent_send: expected a turn id");
      return v;
    }),
  cancel: (session) => call("agent_cancel", { session }, (v) => v === true),
  reset: (session) =>
    call("agent_reset", { session }, (v) => {
      if (typeof v !== "number") throw new Error("agent_reset: expected a turn id");
      return v;
    }),
  preview: (root, message, session) => call("agent_preview", { root, message, session }, parsePreview),
  applyEdit: (editId, session) => call("agent_apply_edit", { editId, session }, parseApplied),
  rejectEdit: (editId, session) => call("agent_reject_edit", { editId, session }, () => undefined),
  setModel: (session, choice) => call("agent_set_model", { session, choice }, () => undefined),
  close: (session) => call("agent_close", { session }, () => undefined),
  chats: (root) => call("agent_chats", { root }, parseChats),
  openChat: (root, session, id) => call("agent_open_chat", { root, session, id }, parseOpenedChat),
  deleteChat: (root, id) => call("agent_delete_chat", { root, id }, () => undefined),
  onEvent: (cb) => listen<unknown>(AGENT_EVENT, (e) => cb(parseAgentPayload(e.payload))),
};

let current: AgentBridge = tauriAgentBridge;

/** Replaces the implementation (tests). */
export function setAgentBridge(next: AgentBridge): void {
  current = next;
}

/** Delegating handle so importers keep working after `setAgentBridge`. */
export const agentBridge: AgentBridge = {
  status: (...a) => current.status(...a),
  send: (...a) => current.send(...a),
  cancel: (...a) => current.cancel(...a),
  reset: (...a) => current.reset(...a),
  preview: (...a) => current.preview(...a),
  applyEdit: (...a) => current.applyEdit(...a),
  rejectEdit: (...a) => current.rejectEdit(...a),
  setModel: (...a) => current.setModel(...a),
  close: (...a) => current.close(...a),
  chats: (...a) => current.chats(...a),
  openChat: (...a) => current.openChat(...a),
  deleteChat: (...a) => current.deleteChat(...a),
  onEvent: (...a) => current.onEvent(...a),
};
