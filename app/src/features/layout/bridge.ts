// The layout feature's Tauri bridge (the shell's `ipc/bridge.ts` is frozen). Rust side:
// `app/src-tauri/src/layout.rs`. Swappable in tests with `setLayoutBridge`.

import { invoke } from "@tauri-apps/api/core";

import { parseOpen, parsePath, parsePolled, parseShown, parseStatus } from "./parse.ts";
import type { LayoutStatus, OpenPayload, PathShown, Polled, Rect, Shown } from "./types.ts";

export interface LayoutBridge {
  /** Null `runDir` = the latest flow run of the project. */
  open(root: string, runDir: string | null): Promise<OpenPayload>;
  showDrc(root: string, runDir: string | null, rule: string, area: Rect): Promise<Shown>;
  showPath(root: string, runDir: string | null, pins: string[]): Promise<PathShown>;
  events(): Promise<Polled>;
  status(): Promise<LayoutStatus>;
  cancel(): Promise<void>;
  close(): Promise<void>;
  /** PNG bytes of a run's layout. */
  thumbnail(root: string, runDir: string): Promise<Uint8Array>;
  /** PNG bytes of a run's layout, large and in the PDK's colours, for the viewer tab. */
  view(root: string, runDir: string): Promise<Uint8Array>;
}

function png(r: unknown): Uint8Array {
  if (r instanceof ArrayBuffer) return new Uint8Array(r);
  if (Array.isArray(r)) return Uint8Array.from(r as number[]);
  throw new Error("layout: the picture is not binary data");
}

async function call(cmd: string, args: Record<string, unknown> = {}): Promise<unknown> {
  try {
    return await invoke(cmd, args);
  } catch (e) {
    // Tauri rejects with the string the Rust command returned.
    throw new Error(e instanceof Error ? e.message : String(e));
  }
}

export const tauriLayoutBridge: LayoutBridge = {
  open: async (root, runDir) => parseOpen(await call("layout_open", { root, runDir })),
  showDrc: async (root, runDir, rule, area) => parseShown(await call("layout_show_drc", { root, runDir, rule, area })),
  showPath: async (root, runDir, pins) => parsePath(await call("layout_show_path", { root, runDir, pins })),
  events: async () => parsePolled(await call("layout_events")),
  status: async () => parseStatus(await call("layout_status")),
  cancel: async () => void (await call("layout_cancel")),
  close: async () => void (await call("layout_close")),
  thumbnail: async (root, runDir) => png(await call("layout_thumbnail", { root, runDir })),
  view: async (root, runDir) => png(await call("layout_view", { root, runDir })),
};

let current: LayoutBridge = tauriLayoutBridge;

export const layoutBridge: LayoutBridge = {
  open: (...a) => current.open(...a),
  showDrc: (...a) => current.showDrc(...a),
  showPath: (...a) => current.showPath(...a),
  events: () => current.events(),
  status: () => current.status(),
  cancel: () => current.cancel(),
  close: () => current.close(),
  thumbnail: (...a) => current.thumbnail(...a),
  view: (...a) => current.view(...a),
};

/** Test hook: swap the bridge. Returns the previous one. */
export function setLayoutBridge(b: LayoutBridge): LayoutBridge {
  const prev = current;
  current = b;
  return prev;
}
