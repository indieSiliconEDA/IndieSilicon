// The schematic feature's Tauri bridge. It lives inside the feature (the shell's `ipc/bridge.ts`
// is frozen), validates what Rust returns, and can be swapped in tests with `setSchematicBridge`.
// Rust side: `app/src-tauri/src/schematic.rs`.

import { invoke } from "@tauri-apps/api/core";

import { parseGenerated } from "./parse.ts";
import type { Generated } from "./types.ts";

export interface SchematicBridge {
  /** Runs the RTL-level Yosys pass for the project at `root` and loads its netlist. */
  generate(args: { root: string; runId: string }): Promise<Generated>;
  /** Kills a running pass (its whole process tree). False when it had already finished. */
  cancel(runId: string): Promise<boolean>;
}

async function call(cmd: string, args: Record<string, unknown>): Promise<unknown> {
  try {
    return await invoke(cmd, args);
  } catch (e) {
    // Tauri rejects with the string the Rust command returned.
    throw new Error(e instanceof Error ? e.message : String(e));
  }
}

export const tauriSchematicBridge: SchematicBridge = {
  generate: async ({ root, runId }) => parseGenerated(await call("schematic_generate", { root, runId })),
  cancel: async (runId) => (await call("schematic_cancel", { runId })) === true,
};

let current: SchematicBridge = tauriSchematicBridge;

export const schematicBridge: SchematicBridge = {
  generate: (...a) => current.generate(...a),
  cancel: (...a) => current.cancel(...a),
};

/** Test hook: swap the bridge. Returns the previous one. */
export function setSchematicBridge(b: SchematicBridge): SchematicBridge {
  const prev = current;
  current = b;
  return prev;
}
