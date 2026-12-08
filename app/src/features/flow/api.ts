// Public API of the flow feature. Other features go through this file only; it imports no React
// components, so it runs in jsdom tests.
//
//   flowStore / useFlow(select)   page state: steps and their live state, the run, history, diff
//   openFlow()                    opens the Flow tab (and reads the steps of the project)
//   runFlow({from, to})           runs the flow: all of it, "run to here" or "rerun from here"
//   cancelFlow()                  stops the run (its process tree is killed)
//   toggleSkip(id)                marks an optional step to be left out of the next runs
//   selectStep(id)                the step shown in the detail drawer
//   refreshHistory() / pickRun(id)  the run history and the two-run comparison
//   startFlowEvents()             subscribes to the backend's event stream (feature init)

import { createStore, useStore } from "../../core/store.ts";
import { openTab } from "../../core/tabs.ts";
import { saveAll } from "../editor/api.ts";
import { getProjectRoot } from "../project/api.ts";
import { flowBridge } from "./bridge.ts";
import { applyEvents, emptyModel, startRun } from "./model.ts";
import type { FlowModel, RunSpec } from "./model.ts";
import type { FlowEvent, FlowEventPayload, FlowInfo, RunDiff, RunEntry } from "./types.ts";

export const FLOW_TAB_KIND = "flow";
export const FLOW_TAB_ID = "flow";

export interface FlowState {
  root: string | null;
  info: FlowInfo | null;
  /** The steps could not be read (broken indie.toml, unknown PDK, ...). */
  infoError: string | null;
  model: FlowModel;
  /** The run in progress. */
  run: { runId: string; cancelling: boolean } | null;
  /** Why the last run could not start or stopped without a result. */
  error: string | null;
  selected: string | null;
  /** Optional steps the user left out. */
  skip: string[];
  history: RunEntry[];
  historyError: string | null;
  /** Ids (`flow/<name>`) of the runs picked for comparison, oldest pick first; at most two. */
  picked: string[];
  diff: RunDiff | null;
  diffError: string | null;
}

const initial = (): FlowState => ({
  root: null,
  info: null,
  infoError: null,
  model: emptyModel(),
  run: null,
  error: null,
  selected: null,
  skip: [],
  history: [],
  historyError: null,
  picked: [],
  diff: null,
  diffError: null,
});

export const flowStore = createStore<FlowState>(initial());

export function useFlow<S>(select: (s: FlowState) => S): S {
  return useStore(flowStore, select);
}

export function resetFlow(): void {
  pending = [];
  flowStore.set(initial());
}

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

export const runRef = (e: RunEntry) => `${e.op}/${e.name}`;

// ---- reading the project -----------------------------------------------------------------

let loadToken = 0;

/** Reads the steps and PDK class. Keeps the states of a project already shown; another project starts clean. */
export async function loadFlow(): Promise<void> {
  const root = getProjectRoot();
  if (!root) {
    flowStore.set({ ...initial() });
    return;
  }
  const token = ++loadToken;
  const sameProject = flowStore.get().root === root;
  try {
    const info = await flowBridge.steps(root);
    if (token !== loadToken) return;
    flowStore.set((s) => {
      const keep = sameProject && s.model.steps.map((x) => x.id).join() === info.steps.map((x) => x.id).join();
      return {
        ...(sameProject ? s : initial()),
        root,
        info,
        infoError: null,
        model: keep || s.run ? s.model : emptyModel(info.steps),
        skip: sameProject ? s.skip.filter((id) => info.steps.some((x) => x.id === id && x.optional)) : [],
      };
    });
  } catch (e) {
    if (token !== loadToken) return;
    flowStore.set((s) => ({ ...(sameProject ? s : initial()), root, info: null, infoError: message(e) }));
  }
  void refreshHistory();
}

export function openFlow(): void {
  openTab({ id: FLOW_TAB_ID, kind: FLOW_TAB_KIND, title: "Flow" });
  void loadFlow();
}

// ---- events ------------------------------------------------------------------------------

/**
 * Log lines wait here for the next tick so a chatty step does not re-render the graph per line.
 * Any other event flushes the queue first, so order is kept.
 */
let pending: FlowEvent[] = [];
let timer: ReturnType<typeof setTimeout> | null = null;

export function flushFlow(): void {
  if (timer) clearTimeout(timer);
  timer = null;
  if (pending.length === 0) return;
  const batch = pending;
  pending = [];
  flowStore.set((s) => ({ ...s, model: applyEvents(s.model, batch) }));
}

export function handleFlowEvent(p: FlowEventPayload): void {
  const run = flowStore.get().run;
  if (!run || run.runId !== p.run_id) return;
  pending.push(p.event);
  if (p.event.event === "step_log") {
    timer ??= setTimeout(flushFlow, 50);
  } else {
    flushFlow();
  }
}

/** Subscribes to the backend's events; returns the unsubscribe function. */
export function startFlowEvents(): () => void {
  let stopped = false;
  let off: (() => void) | undefined;
  void flowBridge.onEvent(handleFlowEvent).then(
    (un) => (stopped ? un() : (off = un)),
    () => undefined,
  );
  return () => {
    stopped = true;
    off?.();
  };
}

// ---- running -----------------------------------------------------------------------------

let runCounter = 0;

export function isRunning(): boolean {
  return flowStore.get().run !== null;
}

/** Runs the flow. `from`/`to` are step ids; the steps marked as skipped are left out. */
export async function runFlow(opts: { from?: string; to?: string } = {}): Promise<void> {
  const root = getProjectRoot();
  const st = flowStore.get();
  if (!root) {
    flowStore.set((s) => ({ ...s, error: "Open a project first." }));
    return;
  }
  if (st.run || st.model.steps.length === 0) return;
  const runId = `flow-${Date.now().toString(36)}-${++runCounter}`;
  const spec: RunSpec = { from: opts.from ?? null, to: opts.to ?? null, skip: st.skip };
  flowStore.set((s) => ({ ...s, run: { runId, cancelling: false }, error: null, model: startRun(s.model, spec) }));
  try {
    await saveAll();
    const result = await flowBridge.run({ root, runId, ...spec });
    flushFlow();
    // A flow that ended without sending FlowFinished (should not happen) still has a result.
    flowStore.set((s) => ({
      ...s,
      model: s.model.outcome ? s.model : { ...s.model, outcome: { ok: result.ok, cancelled: result.cancelled, summary: result.summary } },
    }));
  } catch (e) {
    flushFlow();
    flowStore.set((s) => ({ ...s, error: message(e) }));
  } finally {
    flowStore.set((s) => ({ ...s, run: null }));
    void refreshHistory();
  }
}

export async function cancelFlow(): Promise<void> {
  const run = flowStore.get().run;
  if (!run || run.cancelling) return;
  flowStore.set((s) => ({ ...s, run: { ...run, cancelling: true } }));
  try {
    await flowBridge.cancel(run.runId);
  } catch (e) {
    flowStore.set((s) => ({ ...s, error: message(e) }));
  }
}

// ---- the page ----------------------------------------------------------------------------

export function toggleSkip(id: string): void {
  flowStore.set((s) => {
    if (!s.model.steps.some((x) => x.id === id && x.optional)) return s;
    return { ...s, skip: s.skip.includes(id) ? s.skip.filter((x) => x !== id) : [...s.skip, id] };
  });
}

export function selectStep(id: string | null): void {
  flowStore.set((s) => (s.selected === id ? s : { ...s, selected: id }));
}

// ---- history -----------------------------------------------------------------------------

export async function refreshHistory(): Promise<void> {
  const root = getProjectRoot();
  if (!root) return;
  try {
    const history = await flowBridge.runs(root);
    flowStore.set((s) => {
      // A run that was deleted cannot stay picked.
      const known = new Set(history.map(runRef));
      const picked = s.picked.filter((id) => known.has(id));
      return { ...s, history, historyError: null, picked, diff: picked.length === 2 ? s.diff : null };
    });
  } catch (e) {
    flowStore.set((s) => ({ ...s, historyError: message(e) }));
    return;
  }
  await showLatestRun(root);
}

const sameDir = (a: string | null, b: string | null) => a !== null && b !== null && a.replace(/\\/g, "/").toLowerCase() === b.replace(/\\/g, "/").toLowerCase();

/**
 * Puts the newest flow run on the page (its step results and outcome) when the page shows another one or
 * none: a run made by the autopilot, the CLI or an earlier session. A run in progress is left alone.
 */
async function showLatestRun(root: string): Promise<void> {
  const s = flowStore.get();
  const newest = s.history.find((e) => e.op === "flow");
  if (!newest || s.run || sameDir(newest.dir, s.model.runDir)) return;
  try {
    const last = await flowBridge.last(root);
    if (!last) return;
    flowStore.set((st) =>
      st.run || st.root !== root || sameDir(last.run_dir, st.model.runDir) ? st : { ...st, model: { ...applyEvents(emptyModel(st.model.steps), last.events), runDir: last.run_dir } },
    );
  } catch {
    // The page keeps "not run yet"; the history list still shows the run.
  }
}

/** Picks or unpicks a run; with two picked, loads the metric diff (older run first). */
export async function pickRun(id: string): Promise<void> {
  const root = getProjectRoot();
  flowStore.set((s) => {
    const picked = s.picked.includes(id) ? s.picked.filter((x) => x !== id) : [...s.picked, id].slice(-2);
    return { ...s, picked, diff: null, diffError: null };
  });
  const { picked, history } = flowStore.get();
  if (!root || picked.length !== 2) return;
  // History is newest first: the older run is the baseline.
  const order = (id: string) => history.findIndex((e) => runRef(e) === id);
  const [a, b] = [...picked].sort((x, y) => order(y) - order(x)) as [string, string];
  try {
    const diff = await flowBridge.diff(root, a, b);
    flowStore.set((s) => (s.picked.includes(a) && s.picked.includes(b) ? { ...s, diff } : s));
  } catch (e) {
    flowStore.set((s) => ({ ...s, diffError: message(e) }));
  }
}
