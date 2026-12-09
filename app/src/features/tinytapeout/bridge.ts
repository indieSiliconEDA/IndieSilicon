// Tauri bridge of the Tiny Tapeout export (ADR-021). Rust side: app/src-tauri/src/tapeout.rs.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface TtStatus {
  /** A Fab PDK Tiny Tapeout builds on; otherwise nothing is offered (rule 5). */
  supported: boolean;
  pdk: string | null;
  origin: string | null;
}

export interface TtEdit {
  path: string;
  unified_diff: string;
  rationale: string;
}

/** crates/indie-core/src/tapeout/prepare.rs `Prepared`. */
export interface Prepared {
  name: string;
  already: boolean;
  mapping: string[];
  remote: string;
  edits: TtEdit[];
}

/** The parts of crates/indie-tapeout/src/pipeline.rs `Outcome` the tab shows. */
export interface Outcome {
  package: string;
  steps: string[];
  ready: { ready: boolean; blockers: string[]; notes: string[] };
}

export interface TtEvent {
  kind: "line" | "step";
  text: string;
}

export interface TapeoutBridge {
  status(root: string): Promise<TtStatus>;
  prepare(root: string, remote: string | null): Promise<Prepared>;
  apply(root: string): Promise<string>;
  export(root: string): Promise<Outcome>;
  cancel(): Promise<void>;
  reveal(root: string, path: string): Promise<void>;
  onEvent(cb: (e: TtEvent) => void): Promise<() => void>;
}

async function call<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  try {
    return (await invoke(cmd, args)) as T;
  } catch (e) {
    throw new Error(e instanceof Error ? e.message : String(e));
  }
}

export const tauriTapeoutBridge: TapeoutBridge = {
  status: (root) => call("tt_status", { root }),
  prepare: (root, remote) => call("tt_prepare", { root, remote }),
  apply: (root) => call("tt_apply", { root }),
  export: (root) => call("tt_export", { root }),
  cancel: () => call("tt_cancel"),
  reveal: (root, path) => call("tt_reveal", { root, path }),
  onEvent: (cb) => listen<TtEvent>("indie:tapeout", (e) => cb(e.payload)),
};

let current: TapeoutBridge = tauriTapeoutBridge;

export const tapeoutBridge: TapeoutBridge = {
  status: (...a) => current.status(...a),
  prepare: (...a) => current.prepare(...a),
  apply: (...a) => current.apply(...a),
  export: (...a) => current.export(...a),
  cancel: () => current.cancel(),
  reveal: (...a) => current.reveal(...a),
  onEvent: (cb) => current.onEvent(cb),
};

/** Test hook: swap the bridge. Returns the previous one. */
export function setTapeoutBridge(b: TapeoutBridge): TapeoutBridge {
  const prev = current;
  current = b;
  return prev;
}
