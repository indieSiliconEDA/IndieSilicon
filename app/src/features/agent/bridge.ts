// The agent feature's Tauri bridge. It lives inside the feature (not in `ipc/bridge.ts`, which
// belongs to the shell) and follows the same rules: UI code never calls `invoke` directly,
// every response is validated, and tests swap the implementation with `setAgentBridge`.
//
// The API key never appears here. Rust reads it; the webview only learns whether one exists.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import { parseAgentPayload, parseAgentStatus, parseApplied, parsePreview } from "./parse.ts";
import type { AgentPayload, AgentStatus, AppliedEdit, RequestPreview } from "./types.ts";

export const AGENT_EVENT = "indie:agent-event";

export interface AgentBridge {
  status(root: string | null): Promise<AgentStatus>;
  /** Starts a turn; resolves with its id. The answer streams through `onEvent`. */
  send(root: string, message: string): Promise<number>;
  cancel(): Promise<boolean>;
  /** Ends the conversation. Resolves with the lowest turn id the new one can use. */
  reset(): Promise<number>;
  /** The exact request the next message would send, with the key redacted. */
  preview(root: string, message: string): Promise<RequestPreview>;
  applyEdit(editId: string): Promise<AppliedEdit>;
  rejectEdit(editId: string): Promise<void>;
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
  status: (root) => call("agent_status", { root }, parseAgentStatus),
  send: (root, message) =>
    call("agent_send", { root, message }, (v) => {
      if (typeof v !== "number") throw new Error("agent_send: expected a turn id");
      return v;
    }),
  cancel: () => call("agent_cancel", {}, (v) => v === true),
  reset: () =>
    call("agent_reset", {}, (v) => {
      if (typeof v !== "number") throw new Error("agent_reset: expected a turn id");
      return v;
    }),
  preview: (root, message) => call("agent_preview", { root, message }, parsePreview),
  applyEdit: (editId) => call("agent_apply_edit", { editId }, parseApplied),
  rejectEdit: (editId) => call("agent_reject_edit", { editId }, () => undefined),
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
  cancel: () => current.cancel(),
  reset: () => current.reset(),
  preview: (...a) => current.preview(...a),
  applyEdit: (...a) => current.applyEdit(...a),
  rejectEdit: (...a) => current.rejectEdit(...a),
  onEvent: (...a) => current.onEvent(...a),
};
