// The language server's Tauri bridge (the only caller of the `lsp_*` commands). Transport is
// Tauri IPC: `lsp_send` carries client messages in, `indie:lsp-message` events carry the
// server's out; no socket is opened. Responses and events are validated, and tests swap the
// implementation with `setLspBridge`.
//
// This is the human's editor. Nothing in the agent, toolhost or MCP code uses it.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import type { RpcMessage } from "./rpc.ts";

export const LSP_MESSAGE = "indie:lsp-message";
export const LSP_STATUS = "indie:lsp-status";

export type ServerState = "running" | "restarting" | "stopped" | "failed";

export interface StartInfo {
  session: number;
  /** The backend running the server (`native`, `wsl:Ubuntu`, ...). */
  backend: string;
}

export interface LspMessageEvent {
  session: number;
  message: RpcMessage;
}

export interface LspStatusEvent {
  session: number;
  state: ServerState;
  detail?: string;
  restarts: number;
  /** The last lines the server wrote to stderr, when it failed. */
  log: string[];
}

export interface FormatProblem {
  line?: number;
  column?: number;
  message: string;
}

export interface FormatOutcome {
  /** The formatted text; `null` when nothing changes or Verible could not parse the file. */
  text: string | null;
  problems: FormatProblem[];
}

export interface LspBridge {
  /** Starts slang-server for the project containing `root`, replacing a running session. */
  start(root: string): Promise<StartInfo>;
  send(session: number, message: RpcMessage): Promise<void>;
  stop(): Promise<void>;
  /** Formats editor text as if it were the project file `path`. */
  format(path: string, text: string): Promise<FormatOutcome>;
  onMessage(cb: (e: LspMessageEvent) => void): Promise<() => void>;
  onStatus(cb: (e: LspStatusEvent) => void): Promise<() => void>;
}

type Obj = Record<string, unknown>;

function obj(v: unknown, at: string): Obj {
  if (typeof v !== "object" || v === null || Array.isArray(v)) throw new Error(`${at}: expected an object`);
  return v as Obj;
}

function num(o: Obj, key: string, at: string): number {
  const v = o[key];
  if (typeof v !== "number") throw new Error(`${at}.${key}: expected a number`);
  return v;
}

function str(o: Obj, key: string, at: string): string {
  const v = o[key];
  if (typeof v !== "string") throw new Error(`${at}.${key}: expected a string`);
  return v;
}

export function parseStart(v: unknown): StartInfo {
  const o = obj(v, "lsp_start");
  return { session: num(o, "session", "lsp_start"), backend: str(o, "backend", "lsp_start") };
}

export function parseMessageEvent(v: unknown): LspMessageEvent {
  const o = obj(v, "lsp-message");
  return { session: num(o, "session", "lsp-message"), message: obj(o["message"], "lsp-message.message") as RpcMessage };
}

const STATES = ["running", "restarting", "stopped", "failed"] as const;

export function parseStatusEvent(v: unknown): LspStatusEvent {
  const o = obj(v, "lsp-status");
  const state = str(o, "state", "lsp-status");
  if (!(STATES as readonly string[]).includes(state)) throw new Error(`lsp-status.state: unexpected "${state}"`);
  const log = o["log"];
  const detail = o["detail"];
  return {
    session: num(o, "session", "lsp-status"),
    state: state as ServerState,
    ...(typeof detail === "string" ? { detail } : {}),
    restarts: num(o, "restarts", "lsp-status"),
    log: Array.isArray(log) ? log.filter((l): l is string => typeof l === "string") : [],
  };
}

export function parseFormatOutcome(v: unknown): FormatOutcome {
  const o = obj(v, "lsp_format");
  const text = o["text"];
  if (text !== null && text !== undefined && typeof text !== "string") throw new Error("lsp_format.text: expected a string or null");
  const problems = o["problems"];
  if (!Array.isArray(problems)) throw new Error("lsp_format.problems: expected a list");
  return {
    text: text ?? null,
    problems: problems.map((p, i) => {
      const po = obj(p, `lsp_format.problems[${i}]`);
      const line = po["line"];
      const column = po["column"];
      return {
        message: str(po, "message", `lsp_format.problems[${i}]`),
        ...(typeof line === "number" ? { line } : {}),
        ...(typeof column === "number" ? { column } : {}),
      };
    }),
  };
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

const nothing = () => undefined;

export const tauriLspBridge: LspBridge = {
  start: (root) => call("lsp_start", { root }, parseStart),
  send: (session, message) => call("lsp_send", { session, message }, nothing),
  stop: () => call("lsp_stop", {}, nothing),
  format: (path, text) => call("lsp_format", { path, text }, parseFormatOutcome),
  onMessage: (cb) => listen<unknown>(LSP_MESSAGE, (e) => cb(parseMessageEvent(e.payload))),
  onStatus: (cb) => listen<unknown>(LSP_STATUS, (e) => cb(parseStatusEvent(e.payload))),
};

let current: LspBridge = tauriLspBridge;

/** Replaces the implementation (tests). */
export function setLspBridge(next: LspBridge): void {
  current = next;
}

/** Delegating handle so importers keep working after `setLspBridge`. */
export const lspBridge: LspBridge = {
  start: (root) => current.start(root),
  send: (...a) => current.send(...a),
  stop: () => current.stop(),
  format: (...a) => current.format(...a),
  onMessage: (cb) => current.onMessage(cb),
  onStatus: (cb) => current.onStatus(cb),
};
