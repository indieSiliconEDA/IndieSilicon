// The terminal feature's Tauri bridge (the only caller of the `pty_*` commands). Responses and
// events are validated, and tests swap the implementation with `setPtyBridge`.
//
// The terminal is the human's shell. Nothing in the agent, toolhost or MCP code uses it.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export const PTY_OUTPUT = "indie:pty-output";
export const PTY_EXIT = "indie:pty-exit";

export interface ProfileInfo {
  /** `host` or `wsl:<distro>`. */
  id: string;
  label: string;
}

export interface SpawnedPty {
  id: string;
  title: string;
}

export interface PtyOutput {
  id: string;
  data: string;
}

export interface PtyExit {
  id: string;
  code: number | null;
}

export interface PtyBridge {
  profiles(): Promise<ProfileInfo[]>;
  spawn(profile: string, cwd: string | null, cols: number, rows: number): Promise<SpawnedPty>;
  write(id: string, data: string): Promise<void>;
  resize(id: string, cols: number, rows: number): Promise<void>;
  kill(id: string): Promise<void>;
  /** Ends every session (a reloaded page must not leave shells behind). */
  killAll(): Promise<void>;
  onOutput(cb: (e: PtyOutput) => void): Promise<() => void>;
  onExit(cb: (e: PtyExit) => void): Promise<() => void>;
}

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

export function parseProfiles(v: unknown): ProfileInfo[] {
  if (!Array.isArray(v)) throw new Error("pty_profiles: expected a list");
  return v.map((p, i) => {
    const o = obj(p, `profiles[${i}]`);
    return { id: str(o, "id", `profiles[${i}]`), label: str(o, "label", `profiles[${i}]`) };
  });
}

export function parseSpawned(v: unknown): SpawnedPty {
  const o = obj(v, "spawned");
  return { id: str(o, "id", "spawned"), title: str(o, "title", "spawned") };
}

export function parseOutput(v: unknown): PtyOutput {
  const o = obj(v, "pty-output");
  return { id: str(o, "id", "pty-output"), data: str(o, "data", "pty-output") };
}

export function parseExit(v: unknown): PtyExit {
  const o = obj(v, "pty-exit");
  const code = o["code"];
  if (code !== null && code !== undefined && typeof code !== "number") throw new Error("pty-exit.code: expected a number or null");
  return { id: str(o, "id", "pty-exit"), code: code ?? null };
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

export const tauriPtyBridge: PtyBridge = {
  profiles: () => call("pty_profiles", {}, parseProfiles),
  spawn: (profile, cwd, cols, rows) => call("pty_spawn", { profile, cwd, cols, rows }, parseSpawned),
  write: (id, data) => call("pty_write", { id, data }, nothing),
  resize: (id, cols, rows) => call("pty_resize", { id, cols, rows }, nothing),
  kill: (id) => call("pty_kill", { id }, nothing),
  killAll: () => call("pty_kill_all", {}, nothing),
  onOutput: (cb) => listen<unknown>(PTY_OUTPUT, (e) => cb(parseOutput(e.payload))),
  onExit: (cb) => listen<unknown>(PTY_EXIT, (e) => cb(parseExit(e.payload))),
};

let current: PtyBridge = tauriPtyBridge;

/** Replaces the implementation (tests). */
export function setPtyBridge(next: PtyBridge): void {
  current = next;
}

/** Delegating handle so importers keep working after `setPtyBridge`. */
export const ptyBridge: PtyBridge = {
  profiles: () => current.profiles(),
  spawn: (...a) => current.spawn(...a),
  write: (...a) => current.write(...a),
  resize: (...a) => current.resize(...a),
  kill: (...a) => current.kill(...a),
  killAll: () => current.killAll(),
  onOutput: (cb) => current.onOutput(cb),
  onExit: (cb) => current.onExit(cb),
};
