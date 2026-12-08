// The PDK picker's Tauri bridge (Rust: `flow_pdks`, `flow_set_pdk` in app/src-tauri/src/flow.rs).
// Responses are validated; tests swap it with `setPdkBridge`.

import { invoke } from "@tauri-apps/api/core";

import { parsePdks } from "../onboarding/model.ts";
import type { PdkInfo } from "../onboarding/model.ts";

export interface PdkBridge {
  /** Every catalogue PDK; `installed` is null when the Linux side could not be asked. */
  list(root: string): Promise<PdkInfo[]>;
  /** Writes `[pdk] name` in the project's indie.toml (like `indie pdk use`); returns the name written. */
  use(root: string, name: string): Promise<string>;
}

async function call(cmd: string, args: Record<string, unknown>): Promise<unknown> {
  try {
    return await invoke(cmd, args);
  } catch (e) {
    throw new Error(e instanceof Error ? e.message : String(e));
  }
}

export const tauriPdkBridge: PdkBridge = {
  list: async (root) => parsePdks(await call("flow_pdks", { root })),
  use: async (root, name) => {
    const v = await call("flow_set_pdk", { root, name });
    if (typeof v !== "string") throw new Error("flow_set_pdk: expected the PDK name");
    return v;
  },
};

let current: PdkBridge = tauriPdkBridge;

export function setPdkBridge(next: PdkBridge): void {
  current = next;
}

export const pdkBridge: PdkBridge = {
  list: (...a) => current.list(...a),
  use: (...a) => current.use(...a),
};
