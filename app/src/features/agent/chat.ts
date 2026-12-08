// The conversation model: a list of chat items and a pure reducer from the event stream.
// No React and no Tauri here, so it is tested directly.

import type { GuideSource } from "../assistant/types.ts";
import type { AgentPayload, AgentStatus, TokenUsage } from "./types.ts";

export type ToolStatus = "running" | "ok" | "failed" | "error" | "cancelled";

export interface UserItem {
  kind: "user";
  id: string;
  text: string;
}

export interface AssistantItem {
  kind: "assistant";
  id: string;
  text: string;
  streaming: boolean;
}

export interface ToolItem {
  kind: "tool";
  /** The model's `tool_use` id. */
  id: string;
  name: string;
  input: unknown;
  /** `failed`: the tool ran and reported a failing design (a red sim); `error`: it could not run. */
  status: ToolStatus;
  output?: string;
  startedMs: number;
  durationMs?: number;
}

export type EditStatus = "pending" | "applying" | "applied" | "rejected" | "superseded";

export interface EditItem {
  kind: "edit";
  id: string;
  path: string;
  rationale: string;
  diff: string;
  original: string;
  newContent: string;
  isNewFile: boolean;
  status: EditStatus;
  /** Why the last Apply failed (a stale proposal, unsaved changes, ...). */
  error?: string;
  /** The file changed after the proposal; Apply cannot succeed any more. */
  stale?: boolean;
}

export interface NoticeItem {
  kind: "notice";
  id: string;
  level: "info" | "error";
  text: string;
}

/** The guide excerpts the answer was based on ("Sources used"), added when the turn ends. */
export interface SourcesItem {
  kind: "sources";
  id: string;
  sources: GuideSource[];
}

export type ChatItem = UserItem | AssistantItem | ToolItem | EditItem | NoticeItem | SourcesItem;

export interface Totals {
  input: number;
  output: number;
  cacheRead: number;
}

export interface AgentState {
  items: ChatItem[];
  /** A turn is running or being started. */
  busy: boolean;
  /** The turn whose events are being shown; null until its first event arrives. */
  turn: number | null;
  /** Events of turns below this belong to a conversation that was reset. */
  minTurn: number;
  status: AgentStatus | null;
  statusError: string | null;
  usage: Totals;
  /** Excerpts of the running turn; they become a "Sources used" item when it ends. */
  turnSources: GuideSource[];
}

export const initialState = (): AgentState => ({
  items: [],
  busy: false,
  turn: null,
  minTurn: 0,
  status: null,
  statusError: null,
  usage: { input: 0, output: 0, cacheRead: 0 },
  turnSources: [],
});

let counter = 0;
export function nextItemId(prefix: string): string {
  return `${prefix}${++counter}`;
}

function addUsage(t: Totals, u: TokenUsage): Totals {
  return {
    input: t.input + (u.input_tokens ?? 0) + (u.cache_creation_input_tokens ?? 0),
    output: t.output + (u.output_tokens ?? 0),
    cacheRead: t.cacheRead + (u.cache_read_input_tokens ?? 0),
  };
}

function endStreaming(items: ChatItem[]): ChatItem[] {
  return items.map((i) => (i.kind === "assistant" && i.streaming ? { ...i, streaming: false } : i));
}

/** The end of a turn: tools still running stop, and the sources the guide gave the model are listed. */
function endTurn(state: AgentState, items: ChatItem[]): { items: ChatItem[]; turnSources: GuideSource[] } {
  const sources = state.turnSources;
  return { items: sources.length ? [...items, { kind: "sources", id: nextItemId("s"), sources }] : items, turnSources: [] };
}

/** Marks every tool still running as stopped (the turn ended without a result for it). */
function stopTools(items: ChatItem[], status: ToolStatus): ChatItem[] {
  return items.map((i) => (i.kind === "tool" && i.status === "running" ? { ...i, status } : i));
}

function mapTool(items: ChatItem[], id: string, fn: (t: ToolItem) => ToolItem): ChatItem[] {
  return items.map((i) => (i.kind === "tool" && i.id === id ? fn(i) : i));
}

function mapEdit(items: ChatItem[], id: string, fn: (e: EditItem) => EditItem): ChatItem[] {
  return items.map((i) => (i.kind === "edit" && i.id === id ? fn(i) : i));
}

/** Did a tool result say the design failed (a failing sim or lint) rather than the tool? */
function reportsFailure(data: unknown): boolean {
  return typeof data === "object" && data !== null && (data as Record<string, unknown>)["ok"] === false;
}

/** Folds one streamed event into the conversation. */
export function reduceEvent(state: AgentState, payload: AgentPayload): AgentState {
  if (payload.turn < state.minTurn) return state;
  if (state.turn !== null && payload.turn < state.turn) return state;
  const base: AgentState = state.turn === payload.turn ? state : { ...state, turn: payload.turn, busy: true };
  const e = payload.event;
  const items = base.items;

  switch (e.type) {
    case "text_delta": {
      const last = items[items.length - 1];
      if (last?.kind === "assistant" && last.streaming) {
        return { ...base, items: [...items.slice(0, -1), { ...last, text: last.text + e.text }] };
      }
      return { ...base, items: [...items, { kind: "assistant", id: nextItemId("a"), text: e.text, streaming: true }] };
    }
    case "tool_call_started":
      return {
        ...base,
        items: [
          ...endStreaming(items),
          { kind: "tool", id: e.id, name: e.name, input: e.input, status: "running", startedMs: payload.ts_ms },
        ],
      };
    case "tool_call_result":
      return {
        ...base,
        items: mapTool(items, e.id, (tool) => ({
          ...tool,
          status: e.is_error ? "error" : reportsFailure(e.data) ? "failed" : "ok",
          output: e.output,
          durationMs: Math.max(0, payload.ts_ms - tool.startedMs),
        })),
      };
    case "edit_proposed":
      return {
        ...base,
        items: [
          ...endStreaming(items),
          {
            kind: "edit",
            id: e.edit_id,
            path: e.path,
            rationale: e.rationale,
            diff: e.unified_diff,
            original: e.original,
            newContent: e.new_content,
            isNewFile: e.is_new_file,
            status: "pending",
          },
        ],
      };
    case "edit_superseded":
      return {
        ...base,
        items: mapEdit(items, e.edit_id, (edit) => (edit.status === "pending" ? { ...edit, status: "superseded" } : edit)),
      };
    case "guide_sources":
      return { ...base, turnSources: e.sources };
    case "usage":
      return { ...base, usage: addUsage(base.usage, e.usage) };
    case "notice":
      return { ...base, items: [...items, { kind: "notice", id: nextItemId("n"), level: "info", text: e.message }] };
    case "turn_complete":
      return { ...base, busy: false, ...endTurn(base, stopTools(endStreaming(items), "error")) };
    case "cancelled":
      return {
        ...base,
        busy: false,
        ...endTurn(base, [...stopTools(endStreaming(items), "cancelled"), { kind: "notice", id: nextItemId("n"), level: "info", text: "Stopped." }]),
      };
    case "error":
      return {
        ...base,
        busy: false,
        ...endTurn(base, [...stopTools(endStreaming(items), "error"), { kind: "notice", id: nextItemId("n"), level: "error", text: e.message }]),
      };
  }
}

export function patchEdit(state: AgentState, id: string, patch: Partial<EditItem>): AgentState {
  return { ...state, items: mapEdit(state.items, id, (e) => ({ ...e, ...patch })) };
}

export function findEdit(state: AgentState, id: string): EditItem | undefined {
  return state.items.find((i): i is EditItem => i.kind === "edit" && i.id === id);
}

/**
 * The panel's view of a saved chat (ADR-019), rebuilt from the model messages: what the person
 * typed (a user message's last text block; the project context before it is not shown), the
 * answers, and each tool call as a finished card with its result. Past edit proposals stay tool
 * cards: they are history, never something to apply again.
 */
export function itemsFromMessages(messages: unknown[]): ChatItem[] {
  const items: ChatItem[] = [];
  const blocksOf = (m: unknown): Record<string, unknown>[] => {
    const c = (m as { content?: unknown } | null)?.content;
    return Array.isArray(c) ? c.filter((b): b is Record<string, unknown> => typeof b === "object" && b !== null) : [];
  };
  for (const m of messages) {
    const role = (m as { role?: unknown } | null)?.role;
    const blocks = blocksOf(m);
    if (role === "user") {
      const texts = blocks.filter((b) => b["type"] === "text" && typeof b["text"] === "string");
      const typed = texts[texts.length - 1];
      // `<indie_check>`: the app's own reminder to the model (simulate before claiming a pass), not the person's words.
      if (typed && !String(typed["text"]).startsWith("<indie_check>")) items.push({ kind: "user", id: nextItemId("u"), text: String(typed["text"]) });
      for (const b of blocks) {
        if (b["type"] !== "tool_result") continue;
        const content = typeof b["content"] === "string" ? b["content"] : "";
        let data: unknown = null;
        try {
          data = JSON.parse(content);
        } catch {
          // Plain text output.
        }
        const status: ToolStatus = b["is_error"] === true ? "error" : reportsFailure(data) ? "failed" : "ok";
        const id = String(b["tool_use_id"]);
        for (let i = 0; i < items.length; i++) {
          const t = items[i]!;
          if (t.kind === "tool" && t.id === id) items[i] = { ...t, status, output: content };
        }
      }
    } else if (role === "assistant") {
      for (const b of blocks) {
        if (b["type"] === "text" && typeof b["text"] === "string" && b["text"].trim() !== "") {
          items.push({ kind: "assistant", id: nextItemId("a"), text: b["text"], streaming: false });
        } else if (b["type"] === "tool_use") {
          // No result saved (should not happen: only completed turns are saved) reads as stopped.
          items.push({ kind: "tool", id: String(b["id"]), name: String(b["name"]), input: b["input"], status: "cancelled", startedMs: 0 });
        }
      }
    }
  }
  return items;
}
