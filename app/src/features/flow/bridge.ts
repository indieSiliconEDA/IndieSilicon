// The flow page's Tauri bridge. It lives inside the feature (the shell's `ipc/bridge.ts` is
// frozen), validates what Rust returns, and can be swapped in tests with `setFlowBridge`.
// Rust side: `app/src-tauri/src/flow.rs`.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import { parseDiff, parseEventPayload, parseFlowEvent, parseInfo, parseResult, parseRuns } from "./parse.ts";
import type { FlowEvent, FlowEventPayload, FlowInfo, FlowResult, RunDiff, RunEntry } from "./types.ts";

export const FLOW_EVENT = "indie:flow-event";

export interface FlowBridge {
  /** The steps and PDK class of the project at `root`. Nothing runs. */
  steps(root: string): Promise<FlowInfo>;
  /** Runs the flow; `from`/`to`/`skip` are step ids. Events arrive through `onEvent`. */
  run(args: { root: string; runId: string; from: string | null; to: string | null; skip: string[] }): Promise<FlowResult>;
  /** False when the run had already finished. */
  cancel(runId: string): Promise<boolean>;
  runs(root: string): Promise<RunEntry[]>;
  diff(root: string, a: string, b: string): Promise<RunDiff>;
  /** The newest flow run as events (step results, files, outcome); null when there is none. */
  last(root: string): Promise<{ run_dir: string; events: FlowEvent[] } | null>;
  onEvent(cb: (p: FlowEventPayload) => void): Promise<() => void>;
}

async function call(cmd: string, args: Record<string, unknown>): Promise<unknown> {
  try {
    return await invoke(cmd, args);
  } catch (e) {
    // Tauri rejects with the string the Rust command returned.
    throw new Error(e instanceof Error ? e.message : String(e));
  }
}

export const tauriFlowBridge: FlowBridge = {
  steps: async (root) => parseInfo(await call("flow_steps", { root })),
  run: async ({ root, runId, from, to, skip }) => parseResult(await call("flow_run", { root, runId, from, to, skip })),
  cancel: async (runId) => (await call("flow_cancel", { runId })) === true,
  runs: async (root) => parseRuns(await call("flow_runs", { root })),
  diff: async (root, a, b) => parseDiff(await call("flow_diff", { root, a, b })),
  last: async (root) => {
    const v = (await call("flow_last", { root })) as { run_dir?: unknown; events?: unknown } | null;
    if (v === null) return null;
    if (typeof v.run_dir !== "string" || !Array.isArray(v.events)) throw new Error("flow_last: unexpected reply");
    return { run_dir: v.run_dir, events: v.events.map((e) => parseFlowEvent(e)) };
  },
  onEvent: (cb) =>
    listen<unknown>(FLOW_EVENT, (e) => {
      try {
        cb(parseEventPayload(e.payload));
      } catch (err) {
        console.error("flow event dropped:", err);
      }
    }),
};

let current: FlowBridge = tauriFlowBridge;

export const flowBridge: FlowBridge = {
  steps: (...a) => current.steps(...a),
  run: (...a) => current.run(...a),
  cancel: (...a) => current.cancel(...a),
  runs: (...a) => current.runs(...a),
  diff: (...a) => current.diff(...a),
  last: (...a) => current.last(...a),
  onEvent: (...a) => current.onEvent(...a),
};

/** Test hook: swap the bridge. Returns the previous one. */
export function setFlowBridge(b: FlowBridge): FlowBridge {
  const prev = current;
  current = b;
  return prev;
}
