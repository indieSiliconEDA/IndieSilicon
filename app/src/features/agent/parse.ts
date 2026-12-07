// Runtime validation of what Rust sends. A drift between the Rust payloads and `types.ts`
// fails loudly here (and in the fixture test) instead of rendering `undefined`.

import { parseGuideSources } from "../assistant/parse.ts";
import type { AgentEvent, AgentPayload, AgentStatus, AppliedEdit, ChatSummary, OpenedChat, RequestPreview, SavedChat, TokenUsage } from "./types.ts";

type Obj = Record<string, unknown>;

function obj(v: unknown, at: string): Obj {
  if (typeof v !== "object" || v === null || Array.isArray(v)) throw new Error(`${at}: expected an object`);
  return v as Obj;
}

function str(o: Obj, key: string, at: string): string {
  const v = o[key];
  if (typeof v !== "string") throw new Error(`${at}.${key}: expected a string`);
  return v;
}

function num(o: Obj, key: string, at: string): number {
  const v = o[key];
  if (typeof v !== "number" || !Number.isFinite(v)) throw new Error(`${at}.${key}: expected a number`);
  return v;
}

function bool(o: Obj, key: string, at: string): boolean {
  const v = o[key];
  if (typeof v !== "boolean") throw new Error(`${at}.${key}: expected a boolean`);
  return v;
}

function optNum(v: unknown): number | null | undefined {
  return typeof v === "number" ? v : v === null ? null : undefined;
}

function parseUsage(v: unknown): TokenUsage {
  const o = obj(v, "usage");
  return {
    input_tokens: optNum(o["input_tokens"]),
    output_tokens: optNum(o["output_tokens"]),
    cache_creation_input_tokens: optNum(o["cache_creation_input_tokens"]),
    cache_read_input_tokens: optNum(o["cache_read_input_tokens"]),
  };
}

export function parseAgentEvent(v: unknown): AgentEvent {
  const o = obj(v, "event");
  const type = str(o, "type", "event");
  const at = `event(${type})`;
  switch (type) {
    case "text_delta":
      return { type, text: str(o, "text", at) };
    case "tool_call_started":
      return { type, id: str(o, "id", at), name: str(o, "name", at), input: o["input"] };
    case "tool_call_result":
      return {
        type,
        id: str(o, "id", at),
        name: str(o, "name", at),
        output: str(o, "output", at),
        is_error: bool(o, "is_error", at),
        data: o["data"],
      };
    case "usage":
      return { type, usage: parseUsage(o["usage"]) };
    case "notice":
      return { type, message: str(o, "message", at) };
    case "turn_complete":
    case "cancelled":
      return { type };
    case "error":
      return { type, message: str(o, "message", at) };
    case "edit_proposed":
      return {
        type,
        edit_id: str(o, "edit_id", at),
        tool_call_id: str(o, "tool_call_id", at),
        path: str(o, "path", at),
        rationale: str(o, "rationale", at),
        unified_diff: str(o, "unified_diff", at),
        original: str(o, "original", at),
        new_content: str(o, "new_content", at),
        is_new_file: bool(o, "is_new_file", at),
      };
    case "edit_superseded":
      return { type, edit_id: str(o, "edit_id", at) };
    case "guide_sources":
      return { type, sources: parseGuideSources(o["sources"]) };
    default:
      throw new Error(`event.type: unknown event '${type}'`);
  }
}

export function parseAgentPayload(v: unknown): AgentPayload {
  const o = obj(v, "payload");
  const p: AgentPayload = { turn: num(o, "turn", "payload"), ts_ms: num(o, "ts_ms", "payload"), event: parseAgentEvent(o["event"]) };
  if (typeof o["session"] === "string") p.session = o["session"];
  return p;
}

export function parseAgentStatus(v: unknown): AgentStatus {
  const o = obj(v, "status");
  const source = o["source"];
  if (source !== null && source !== "environment" && source !== "keychain") {
    throw new Error(`status.source: expected "environment" | "keychain" | null`);
  }
  const status: AgentStatus = { configured: bool(o, "configured", "status"), source, model: str(o, "model", "status") };
  if (typeof o["error"] === "string") status.error = o["error"];
  return status;
}

export function parseApplied(v: unknown): AppliedEdit {
  const o = obj(v, "applied");
  return { path: str(o, "path", "applied"), new_content: str(o, "new_content", "applied") };
}

export function parsePreview(v: unknown): RequestPreview {
  const o = obj(v, "preview");
  const request = obj(o["request"], "preview.request");
  if (typeof request["error"] === "string") throw new Error(request["error"]);
  const headers = request["headers"] == null ? {} : obj(request["headers"], "preview.request.headers");
  return {
    request: {
      method: str(request, "method", "preview.request"),
      url: str(request, "url", "preview.request"),
      headers: Object.fromEntries(Object.entries(headers).map(([k, val]) => [k, String(val)])),
      body: request["body"],
    },
    context: typeof o["context"] === "string" ? o["context"] : null,
    history_messages: num(o, "history_messages", "preview"),
  };
}

function chatHead(o: Obj, at: string): Omit<ChatSummary, "messages"> {
  return { id: str(o, "id", at), title: str(o, "title", at), created_ms: num(o, "created_ms", at), updated_ms: num(o, "updated_ms", at), model: str(o, "model", at) };
}

export function parseChats(v: unknown): ChatSummary[] {
  if (!Array.isArray(v)) throw new Error("chats: expected an array");
  return v.map((x, i) => {
    const o = obj(x, `chats[${i}]`);
    return { ...chatHead(o, `chats[${i}]`), messages: num(o, "messages", `chats[${i}]`) };
  });
}

export function parseOpenedChat(v: unknown): OpenedChat {
  const o = obj(v, "opened");
  if (o["kind"] === "already_open") return { kind: "already_open", session: str(o, "session", "opened") };
  if (o["kind"] !== "opened") throw new Error(`opened.kind: expected "opened" | "already_open"`);
  const c = obj(o["chat"], "opened.chat");
  if (!Array.isArray(c["messages"])) throw new Error("opened.chat.messages: expected an array");
  const chat: SavedChat = { ...chatHead(c, "opened.chat"), messages: c["messages"] };
  return { kind: "opened", chat };
}
