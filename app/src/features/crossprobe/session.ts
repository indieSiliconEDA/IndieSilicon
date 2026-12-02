// The elaboration index of the open project, as the UI sees it: build it on demand, keep it
// current in the background (after a save, after a run), and say why when it cannot be built.
//
// Building runs slang (about 100 ms for a small design) through `indie-core`; Rust skips the run
// when no source changed since the last build, so asking often is cheap.

import { createStore, useStore } from "../../core/store.ts";
import { tabsStore } from "../../core/tabs.ts";
import { getProjectRoot, projectStore } from "../project/api.ts";
import { onRunFinished } from "../runs/api.ts";
import { crossprobeBridge } from "./bridge.ts";
import type { IndexStatus } from "./types.ts";

export type Phase =
  /** Nothing asked for yet. */
  | "idle"
  | "building"
  /** An index is available (it may be stale or from before an error; see `status`). */
  | "ready"
  /** slang ran and the design has errors, and there is no earlier good index. */
  | "failed"
  /** slang could not run at all (not installed, no sources). Background rebuilds stop until a manual retry. */
  | "unavailable";

export interface IndexState {
  phase: Phase;
  status: IndexStatus | null;
  /** One line for the user: why it failed, or that it shows an older elaboration. */
  message: string | null;
}

const initial: IndexState = { phase: "idle", status: null, message: null };

export const indexStore = createStore<IndexState>(initial);

export function useIndexState(): IndexState {
  return useStore(indexStore);
}

let runCounter = 0;
let inflight: Promise<IndexState> | null = null;
let currentRunId: string | null = null;
let autoEnabled = true;
let builtForRoot: string | null = null;

/** Forgets everything (a different project was opened). */
export function resetIndex(): void {
  inflight = null;
  currentRunId = null;
  autoEnabled = true;
  builtForRoot = null;
  indexStore.set(initial);
}

function describe(status: IndexStatus): string | null {
  if (status.newer_failure) return `The design has errors (${status.newer_failure}); showing the last good elaboration.`;
  return null;
}

/**
 * Makes sure there is an index no older than the saved sources, building it if needed. Never
 * rejects: the outcome is in the returned state. `force` rebuilds even when the index is current
 * and retries after "unavailable".
 */
export function ensureIndex(opts: { force?: boolean } = {}): Promise<IndexState> {
  const root = getProjectRoot();
  if (!root) return Promise.resolve(initial);
  if (inflight) return inflight;
  const state = indexStore.get();
  if (!opts.force && state.phase === "unavailable") return Promise.resolve(state);

  const runId = `xp-${Date.now().toString(36)}-${++runCounter}`;
  currentRunId = runId;
  indexStore.set((s) => ({ ...s, phase: "building" }));
  const job = (async (): Promise<IndexState> => {
    try {
      const built = await crossprobeBridge.build({ root, runId, force: opts.force ?? false });
      if (getProjectRoot() !== root) return indexStore.get();
      builtForRoot = root;
      const next: IndexState = built.status.available
        ? { phase: "ready", status: built.status, message: describe(built.status) }
        : {
            phase: "failed",
            status: built.status,
            message: built.record?.diagnostics.find((d) => d.severity === "error")?.message ?? built.record?.summary ?? "The design could not be elaborated.",
          };
      indexStore.set(next);
      return next;
    } catch (e) {
      const next: IndexState = { phase: "unavailable", status: null, message: e instanceof Error ? e.message : String(e) };
      autoEnabled = false;
      if (getProjectRoot() === root) indexStore.set(next);
      return next;
    } finally {
      inflight = null;
      currentRunId = null;
    }
  })();
  inflight = job;
  return job;
}

/** Cancels a build in progress (slang's process tree is killed). */
export async function cancelBuild(): Promise<void> {
  const id = currentRunId;
  if (id) await crossprobeBridge.cancel(id).catch(() => false);
}

// ---- background rebuilds ------------------------------------------------------------------

let timer: ReturnType<typeof setTimeout> | null = null;

/** Rebuilds soon, once; bursts of saves collapse into one build. Does nothing after "unavailable". */
export function scheduleRebuild(delayMs = 700): void {
  if (!autoEnabled || !getProjectRoot()) return;
  if (timer) clearTimeout(timer);
  timer = setTimeout(() => {
    timer = null;
    void ensureIndex();
  }, delayMs);
}

const isHdlFile = (path: unknown) => typeof path === "string" && /\.(v|sv|vh|svh)$/i.test(path);

/**
 * Keeps the index current: after a project opens, after a Verilog/SystemVerilog file is saved (its
 * tab goes from unsaved to saved), and after a run finishes (sims can be preceded by edits made
 * outside the editor). Returns the cleanup.
 */
export function installAutoRebuild(): () => void {
  let lastRoot = getProjectRoot();
  const offProject = projectStore.subscribe(() => {
    const root = getProjectRoot();
    if (root === lastRoot) return;
    lastRoot = root;
    resetIndex();
    if (root) scheduleRebuild(300);
  });

  let wasDirty = new Set(Object.keys(tabsStore.get().dirty));
  const offTabs = tabsStore.subscribe(() => {
    const { dirty, tabs } = tabsStore.get();
    const now = new Set(Object.keys(dirty));
    for (const id of wasDirty) {
      if (now.has(id)) continue;
      const tab = tabs.find((t) => t.id === id);
      if (tab?.kind === "file" && isHdlFile(tab.params?.["path"])) scheduleRebuild();
    }
    wasDirty = now;
  });

  const offRuns = onRunFinished(() => scheduleRebuild(300));
  if (lastRoot) scheduleRebuild(300);
  return () => {
    offProject();
    offTabs();
    offRuns();
    if (timer) clearTimeout(timer);
    timer = null;
  };
}

/** Whether the index was built for the project that is open now (tests and the status line). */
export function isBuiltForCurrentProject(): boolean {
  return builtForRoot !== null && builtForRoot === getProjectRoot();
}
