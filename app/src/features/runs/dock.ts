// State of the dock's Runs and Logs tabs: the project's runs of every operation (read from `runs/`
// through the core, `runs_list`) and which run the Logs tab shows. Presentation only: the numbers,
// statuses and logs all come from the core.

import { showBottomPanel } from "../../core/layout.ts";
import { createStore, useStore } from "../../core/store.ts";
import { dockApi } from "../../ipc/index.ts";
import type { DockRun, RunRecord } from "../../ipc/index.ts";
import { flowStore } from "../flow/api.ts";
import { getProjectRoot, projectStore } from "../project/api.ts";
import { onTestsFinished } from "../tests/api.ts";
import { onRunFinished, runsStore } from "./api.ts";

/** Rows asked for; the core caps it too. */
export const RUNS_LIMIT = 300;
/** Log bytes asked for; the core caps it too. */
export const LOG_BYTES = 2 * 1024 * 1024;
/** Selection value for the operation that is running now (and, after it ends, its streamed output). */
export const LIVE = "live";

export interface DockState {
  runs: DockRun[];
  refreshing: boolean;
  error: string | null;
  /** `LIVE`, a run id (`op/name`), or null: follow the latest run. */
  selected: string | null;
}

export const dockStore = createStore<DockState>({ runs: [], refreshing: false, error: null, selected: null });

export function useDock<S>(select: (s: DockState) => S): S {
  return useStore(dockStore, select);
}

let latest = 0;

/** Re-reads the run list of the open project. Never rejects; a failure is kept in `error`. */
export async function refreshRuns(): Promise<void> {
  const root = getProjectRoot();
  const mine = ++latest;
  if (!root) {
    dockStore.set((s) => ({ ...s, runs: [], refreshing: false, error: null }));
    return;
  }
  dockStore.set((s) => ({ ...s, refreshing: true }));
  try {
    const runs = await dockApi.runsList(root, RUNS_LIMIT);
    if (mine === latest) dockStore.set((s) => ({ ...s, runs, refreshing: false, error: null }));
  } catch (e) {
    if (mine === latest) dockStore.set((s) => ({ ...s, refreshing: false, error: e instanceof Error ? e.message : String(e) }));
  }
}

export function selectRun(id: string | null): void {
  dockStore.set((s) => (s.selected === id ? s : { ...s, selected: id }));
}

/** Selects a run and shows its log. */
export function openRun(id: string): void {
  selectRun(id);
  showBottomPanel("logs");
}

const firstSeen = new Map<string, number>();

/** When the Runs tab first saw this run going (the elapsed time of its live row counts from here). */
export function liveSince(runId: string): number {
  let at = firstSeen.get(runId);
  if (at === undefined) {
    at = Date.now();
    firstSeen.set(runId, at);
    if (firstSeen.size > 20) firstSeen.delete(firstSeen.keys().next().value!);
  }
  return at;
}

/** `op/name` of a finished run, from the folder the core wrote it to. */
export function runIdOf(record: RunRecord | null | undefined): string | null {
  const parts = record?.run_dir.replace(/\\/g, "/").split("/").filter(Boolean);
  return parts && parts.length >= 2 ? parts.slice(-2).join("/") : null;
}

/**
 * The run that is running now has no `run.json` yet, so the scan lists it as incomplete: the live row stands
 * in for it. Returns the runs to list and that stand-in entry (it carries the live run's number).
 */
export function visibleRuns(runs: DockRun[], running: { op: string } | null): { shown: DockRun[]; hidden: DockRun | undefined } {
  const hidden = running ? runs.find((r) => r.op === running.op && r.status === "incomplete") : undefined;
  return { shown: hidden ? runs.filter((r) => r !== hidden) : runs, hidden };
}

export type LogTarget = { kind: "store" } | { kind: "disk"; run: DockRun } | { kind: "missing" };

/**
 * Which log the Logs tab shows. The session's streamed output (`store`) is used for the live run and
 * for the run that just ended in this session; every other run is read from its `log.txt`.
 */
export function pickLogTarget(a: {
  selected: string | null;
  runs: DockRun[];
  running: boolean;
  sessionRunId: string | null;
  hasStoreLines: boolean;
  refreshing: boolean;
}): LogTarget {
  if (a.selected === LIVE) return { kind: "store" };
  if (a.selected) {
    const run = a.runs.find((r) => r.id === a.selected);
    return run ? { kind: "disk", run } : { kind: "missing" };
  }
  if (a.running) return { kind: "store" };
  const newest = a.runs[0];
  if (a.hasStoreLines && (!newest || newest.id === a.sessionRunId || a.refreshing)) return { kind: "store" };
  return newest ? { kind: "disk", run: newest } : { kind: "store" };
}

/** Keeps the list current: when the project changes and when a run, test run or flow run ends. */
export function startRunsDock(): () => void {
  let root = getProjectRoot();
  let wasRunning = runsStore.get().current !== null;
  const offProject = projectStore.subscribe(() => {
    const next = getProjectRoot();
    if (next === root) return;
    root = next;
    selectRun(null);
    void refreshRuns();
  });
  // A new run makes the Logs tab follow it again.
  const offStart = runsStore.subscribe(() => {
    const running = runsStore.get().current !== null;
    if (running && !wasRunning) selectRun(null);
    wasRunning = running;
  });
  const offRuns = onRunFinished(() => void refreshRuns());
  const offTests = onTestsFinished(() => void refreshRuns());
  let flowRunning = flowStore.get().run !== null;
  const offFlow = flowStore.subscribe(() => {
    const running = flowStore.get().run !== null;
    if (flowRunning && !running) void refreshRuns();
    flowRunning = running;
  });
  void refreshRuns();
  return () => {
    offProject();
    offStart();
    offRuns();
    offTests();
    offFlow();
  };
}
