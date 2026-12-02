// The config editor's Tauri bridge (the shell's `ipc/bridge.ts` is frozen). Rust side:
// `app/src-tauri/src/flow_config.rs`. None of these commands touches a file: indie.toml is read
// and written through the project file commands (`api.readFile`/`api.writeFile`).

import { invoke } from "@tauri-apps/api/core";

import { parseInfo, parseView } from "./parse.ts";
import type { ConfigInfo, ConfigView } from "./types.ts";

export interface ConfigBridge {
  /** The variables of the project's engine. */
  vars(root: string): Promise<ConfigInfo>;
  /** Applies `set`/`unset` to the text of indie.toml (comments stay); nothing is written. */
  edit(engine: string, text: string, set: Record<string, unknown>, unset: string[]): Promise<ConfigView>;
  /** Validates a whole indie.toml text; rejects with the parser's message. */
  check(engine: string, text: string): Promise<ConfigView>;
}

async function call(cmd: string, args: Record<string, unknown>): Promise<unknown> {
  try {
    return await invoke(cmd, args);
  } catch (e) {
    // Tauri rejects with the string the Rust command returned.
    throw new Error(e instanceof Error ? e.message : String(e));
  }
}

export const tauriConfigBridge: ConfigBridge = {
  vars: async (root) => parseInfo(await call("flow_config_vars", { root })),
  edit: async (engine, text, set, unset) => parseView(await call("flow_config_edit", { engine, text, set, unset })),
  check: async (engine, text) => parseView(await call("flow_config_check", { engine, text })),
};

let current: ConfigBridge = tauriConfigBridge;

export const configBridge: ConfigBridge = {
  vars: (...a) => current.vars(...a),
  edit: (...a) => current.edit(...a),
  check: (...a) => current.check(...a),
};

/** Test hook: swap the bridge. Returns the previous one. */
export function setConfigBridge(b: ConfigBridge): ConfigBridge {
  const prev = current;
  current = b;
  return prev;
}
