// The Test Explorer's Tauri bridge. It lives inside the feature (the shell's `ipc/bridge.ts` is
// frozen), validates what Rust returns, and can be swapped in tests with `setTestsBridge`.
// Rust side: `app/src-tauri/src/tests.rs`.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import { parseCoreEvent, parseRunRecord } from "../../ipc/index.ts";
import type { CoreEvent, RunRecord } from "../../ipc/index.ts";
import { parseListing } from "./parse.ts";
import type { TestsListing } from "./types.ts";

export const TESTS_EVENT = "indie:tests-event";

/** Coverage of one file: the instrumented lines that were hit and missed (1-based). */
export interface FileCoverage {
  /** Absolute host path. */
  path: string;
  line_pct: number;
  hit: number[];
  miss: number[];
}

export interface CoverageReport {
  /** The run directory the numbers come from. */
  run_dir: string;
  total_pct: number;
  files: FileCoverage[];
}

export interface TestsEventPayload {
  run_id: string;
  event: CoreEvent;
}

export interface TestsBridge {
  /** Lists cocotb tests and the plain testbench of the project at `root`. Nothing runs. */
  list(root: string): Promise<TestsListing>;
  /** Runs cocotb tests (`names` empty = all). `waves` dumps a waveform for this run only. */
  run(args: { root: string; names: string[]; seed?: number; waves: boolean; runId: string }): Promise<RunRecord>;
  /** Runs the `[sim]` testbench, optionally with coverage (Verilator only). */
  runSim(args: { root: string; coverage: boolean; runId: string }): Promise<RunRecord>;
  /** False when the run had already finished. */
  cancel(runId: string): Promise<boolean>;
  /** Newest coverage of the project, or null when no run collected any. */
  coverage(root: string): Promise<CoverageReport | null>;
  onEvent(cb: (payload: TestsEventPayload) => void): Promise<() => void>;
}

function fail(e: unknown): never {
  // Tauri rejects with the string the Rust command returned.
  throw new Error(e instanceof Error ? e.message : String(e));
}

async function call(cmd: string, args: Record<string, unknown>): Promise<unknown> {
  try {
    return await invoke(cmd, args);
  } catch (e) {
    return fail(e);
  }
}

function isNumberList(v: unknown): v is number[] {
  return Array.isArray(v) && v.every((x) => typeof x === "number");
}

export function parseCoverage(v: unknown): CoverageReport | null {
  if (v === null || v === undefined) return null;
  const o = v as Record<string, unknown>;
  if (typeof o !== "object" || typeof o["run_dir"] !== "string" || typeof o["total_pct"] !== "number" || !Array.isArray(o["files"])) {
    throw new Error("coverage_latest: unexpected response");
  }
  const files = (o["files"] as unknown[]).map((f, i) => {
    const x = f as Record<string, unknown>;
    if (typeof x?.["path"] !== "string" || typeof x["line_pct"] !== "number" || !isNumberList(x["hit"]) || !isNumberList(x["miss"])) {
      throw new Error(`coverage_latest.files[${i}]: unexpected shape`);
    }
    return { path: x["path"], line_pct: x["line_pct"], hit: x["hit"], miss: x["miss"] };
  });
  return { run_dir: o["run_dir"], total_pct: o["total_pct"], files };
}

export const tauriTestsBridge: TestsBridge = {
  list: async (root) => parseListing(await call("tests_list", { root })),
  run: async ({ root, names, seed, waves, runId }) => parseRunRecord(await call("tests_run", { root, names, seed: seed ?? null, waves, runId })),
  runSim: async ({ root, coverage, runId }) => parseRunRecord(await call("tests_run_sim", { root, coverage, runId })),
  cancel: async (runId) => (await call("tests_cancel", { runId })) === true,
  coverage: async (root) => parseCoverage(await call("coverage_latest", { root })),
  onEvent: (cb) =>
    listen<unknown>(TESTS_EVENT, (e) => {
      const p = e.payload as { run_id?: unknown; event?: unknown };
      if (typeof p?.run_id !== "string") return;
      cb({ run_id: p.run_id, event: parseCoreEvent(p.event) });
    }),
};

let current: TestsBridge = tauriTestsBridge;

export const testsBridge: TestsBridge = {
  list: (...a) => current.list(...a),
  run: (...a) => current.run(...a),
  runSim: (...a) => current.runSim(...a),
  cancel: (...a) => current.cancel(...a),
  coverage: (...a) => current.coverage(...a),
  onEvent: (...a) => current.onEvent(...a),
};

/** Test hook: swap the bridge. Returns the previous one. */
export function setTestsBridge(b: TestsBridge): TestsBridge {
  const prev = current;
  current = b;
  return prev;
}
