// The signoff page's Tauri bridge (the shell's `ipc/bridge.ts` is frozen). Rust side:
// `app/src-tauri/src/signoff.rs`. Swappable in tests with `setSignoffBridge`.

import { invoke } from "@tauri-apps/api/core";

import { parseReport } from "./parse.ts";
import type { SignoffReport } from "./types.ts";

export interface SignoffBridge {
  /** Empty `runDir` = the project's latest flow run; empty `pdk` = `[pdk] name` of indie.toml. */
  collect(args: { root: string | null; runDir: string; pdk: string }): Promise<SignoffReport>;
}

export const tauriSignoffBridge: SignoffBridge = {
  async collect({ root, runDir, pdk }) {
    try {
      return parseReport(await invoke("signoff_collect", { root, runDir: runDir || null, pdk: pdk || null }));
    } catch (e) {
      // Tauri rejects with the string the Rust command returned.
      throw new Error(e instanceof Error ? e.message : String(e));
    }
  },
};

let current: SignoffBridge = tauriSignoffBridge;

export const signoffBridge: SignoffBridge = { collect: (...a) => current.collect(...a) };

/** Test hook: swap the bridge. Returns the previous one. */
export function setSignoffBridge(b: SignoffBridge): SignoffBridge {
  const prev = current;
  current = b;
  return prev;
}
