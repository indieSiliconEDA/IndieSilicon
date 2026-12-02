// The cross-probe feature's Tauri bridge. Like the schematic's, it lives inside the feature (the
// shell's `ipc/bridge.ts` is frozen), validates what Rust returns, and can be swapped in tests with
// `setCrossprobeBridge`. Rust side: `app/src-tauri/src/crossprobe.rs`.

import { invoke } from "@tauri-apps/api/core";

import { parseBuilt, parseConnections, parseFindResult, parseHits, parseStatus } from "./parse.ts";
import type { Built, Connections, FindResult, IndexStatus, SignalHit } from "./types.ts";

export interface CrossprobeBridge {
  /** Builds the elaboration index when it is missing or stale (or `force`d). Rejects when slang cannot run. */
  build(args: { root: string; runId: string; force: boolean }): Promise<Built>;
  /** Kills a running build. False when it had already finished. */
  cancel(runId: string): Promise<boolean>;
  /** The index on disk, without building. */
  status(root: string): Promise<IndexStatus>;
  /** The signals an identifier can mean. `file` is project-relative. */
  find(args: { root: string; name: string; file?: string; line?: number }): Promise<FindResult>;
  /** The signals a waveform's hierarchical name stands for. */
  resolvePath(args: { root: string; path: string }): Promise<SignalHit[]>;
  /** Drivers and loads of the signal at an exact path; null when there is none. */
  connections(args: { root: string; path: string }): Promise<Connections | null>;
}

async function call(cmd: string, args: Record<string, unknown>): Promise<unknown> {
  try {
    return await invoke(cmd, args);
  } catch (e) {
    // Tauri rejects with the string the Rust command returned.
    throw new Error(e instanceof Error ? e.message : String(e));
  }
}

export const tauriCrossprobeBridge: CrossprobeBridge = {
  build: async ({ root, runId, force }) => parseBuilt(await call("crossprobe_build", { root, runId, force })),
  cancel: async (runId) => (await call("crossprobe_cancel", { runId })) === true,
  status: async (root) => parseStatus(await call("crossprobe_status", { root })),
  find: async ({ root, name, file, line }) =>
    parseFindResult(await call("crossprobe_find", { root, name, file: file ?? null, line: line ?? null })),
  resolvePath: async ({ root, path }) => parseHits(await call("crossprobe_resolve_path", { root, path })),
  connections: async ({ root, path }) => parseConnections(await call("crossprobe_connections", { root, path })),
};

let current: CrossprobeBridge = tauriCrossprobeBridge;

export const crossprobeBridge: CrossprobeBridge = {
  build: (a) => current.build(a),
  cancel: (r) => current.cancel(r),
  status: (r) => current.status(r),
  find: (a) => current.find(a),
  resolvePath: (a) => current.resolvePath(a),
  connections: (a) => current.connections(a),
};

/** Test hook: swap the bridge. Returns the previous one. */
export function setCrossprobeBridge(b: CrossprobeBridge): CrossprobeBridge {
  const prev = current;
  current = b;
  return prev;
}
