// Public API of the tests feature. Other features (coverage, and later the command palette or the
// agent panel) go through this file only. It imports no React components and no Monaco, so it
// runs in jsdom tests.
//
//   testsStore / useTests(select)   the explorer's state: listing, entries, the run in progress
//   refreshTests()                  re-reads the listing (cocotb tests and the [sim] testbench)
//   runTests({names, waves, ...})   runs cocotb tests; runFailedTests() reruns the failed ones
//   runSimEntry({coverage})         runs the plain [sim] testbench (one entry), optionally with coverage
//   cancelTests()                   stops the run in progress (its process tree is killed)
//   openFailure(entry)              opens the editor at the file:line of a failure
//   waveformFor(entry) / openWaveformFor(entry) / runWithWaveform(entry)
//   onTestsFinished(cb)             called with every finished record of a run started here

import { createStore, safeStorage, useStore } from "../../core/store.ts";
import type { RunRecord } from "../../ipc/index.ts";
import { saveAll, openFile } from "../editor/api.ts";
import { getProjectRoot, projectStore, refreshTree } from "../project/api.ts";
import { cancelledOf, onRunFinished, runsStore, shortCommand } from "../runs/api.ts";
import { openWaveform, waveformActionFor } from "../waveform/api.ts";
import { testsBridge } from "./bridge.ts";
import type { CoverageReport, TestsEventPayload } from "./bridge.ts";
import {
  SIM_ID,
  applyCocotbRecord,
  applyLine,
  applySimRecord,
  buildEntries,
  clearPending,
  failedIds,
  markQueued,
  markSimRunning,
} from "./model.ts";
import type { TestEntry } from "./model.ts";
import { parseResults } from "./parse.ts";
import type { TestsListing } from "./types.ts";

export type { CoverageReport } from "./bridge.ts";
export type { TestEntry } from "./model.ts";
export { SIM_ID, formatDuration, summarize } from "./model.ts";

/** Lines of output kept for the run in progress or the last one. */
export const MAX_OUTPUT = 1500;

const WAVES_KEY = "indie.tests.waves";

export interface ActiveRun {
  runId: string;
  kind: "cocotb" | "sim";
  /** The entries it was asked to run; null = all. */
  ids: string[] | null;
  cancelling: boolean;
}

export interface TestsState {
  root: string | null;
  listing: TestsListing | null;
  /** The listing could not be read (broken indie.toml, ...). */
  listError: string | null;
  loading: boolean;
  entries: TestEntry[];
  run: ActiveRun | null;
  /** Output of the run in progress, or of the last one. */
  output: string[];
  /** A run that could not start or produced no result: the reason, shown above the tree. */
  banner: string | null;
  /** Dump a waveform on every cocotb run (the "Waveform" checkbox). */
  waves: boolean;
  /** The waveform the last cocotb run left, and which entries it covers (null = all). */
  lastWaves: { path: string; ids: string[] | null } | null;
  /** Seed of the last cocotb run (cocotb prints it; rerun with it to reproduce). */
  seed: number | null;
}

function loadWaves(): boolean {
  return safeStorage.get(WAVES_KEY) === "1";
}

const initial = (): TestsState => ({
  root: null,
  listing: null,
  listError: null,
  loading: false,
  entries: [],
  run: null,
  output: [],
  banner: null,
  waves: loadWaves(),
  lastWaves: null,
  seed: null,
});

export const testsStore = createStore<TestsState>(initial());

export function useTests<S>(select: (s: TestsState) => S): S {
  return useStore(testsStore, select);
}

export function setWaves(on: boolean): void {
  safeStorage.set(WAVES_KEY, on ? "1" : "0");
  testsStore.set((s) => ({ ...s, waves: on }));
}

/** True while a run started here is going, or one of the toolbar's operations. */
export function isBusy(): boolean {
  return testsStore.get().run !== null || runsStore.get().current !== null;
}

// ---- finished listeners ----------------------------------------------------------------

const finished = new Set<(record: RunRecord) => void>();

/** Called with the record of every run started from the explorer (also failed and cancelled ones). */
export function onTestsFinished(cb: (record: RunRecord) => void): () => void {
  finished.add(cb);
  return () => finished.delete(cb);
}

// ---- listing ---------------------------------------------------------------------------

let listToken = 0;

/** Re-reads the cocotb tests and the `[sim]` testbench of the open project. */
export async function refreshTests(): Promise<void> {
  const root = getProjectRoot();
  const token = ++listToken;
  if (!root) {
    testsStore.set({ ...initial(), waves: testsStore.get().waves });
    return;
  }
  testsStore.set((s) => ({ ...s, root, loading: true, listError: null }));
  try {
    const listing = await testsBridge.list(root);
    if (token !== listToken) return;
    testsStore.set((s) => ({ ...s, root, listing, loading: false, entries: buildEntries(listing, s.entries) }));
  } catch (e) {
    if (token !== listToken) return;
    testsStore.set((s) => ({ ...s, root, loading: false, listing: null, entries: [], listError: e instanceof Error ? e.message : String(e) }));
  }
}

// ---- runs ------------------------------------------------------------------------------

let runCounter = 0;
const newRunId = () => `test-${Date.now().toString(36)}-${++runCounter}`;

function pushOutput(lines: string[]): void {
  if (lines.length === 0) return;
  testsStore.set((s) => {
    const output = s.output.concat(lines);
    return { ...s, output: output.length > MAX_OUTPUT ? output.slice(output.length - MAX_OUTPUT) : output };
  });
}

/** Folds one streamed core event of the run in progress into the output and the live statuses. */
export function handleTestsEvent(p: TestsEventPayload): void {
  const run = testsStore.get().run;
  if (!run || run.runId !== p.run_id) return;
  const ev = p.event;
  if (ev.event === "run_started") {
    pushOutput([`[indie] ${ev.op} started`]);
  } else if (ev.event === "command") {
    pushOutput([`$ [${ev.backend}] ${shortCommand(ev.argv)}`]);
  } else {
    pushOutput([ev.text]);
    if (run.kind === "cocotb") {
      const text = ev.text;
      testsStore.set((s) => {
        const entries = applyLine(s.entries, text);
        return entries === s.entries ? s : { ...s, entries };
      });
    }
  }
}

/** Shows the record where the rest of the app looks for it: status bar, Problems, Output button. */
function publish(record: RunRecord): void {
  runsStore.set((s) => ({ ...s, latest: { ...s.latest, [record.op]: record }, last: { op: record.op, record } }));
}

interface Started {
  runId: string;
}

function begin(kind: "cocotb" | "sim", ids: string[] | null, mark: (e: TestEntry[]) => TestEntry[]): Started {
  const runId = newRunId();
  testsStore.set((s) => ({ ...s, run: { runId, kind, ids, cancelling: false }, entries: mark(s.entries), output: [], banner: null }));
  return { runId };
}

function failureBanner(record: RunRecord): string | null {
  if (record.ok || parseResults(record.metrics).length > 0) return null;
  if (cancelledOf(record)) return null;
  const detail = record.diagnostics.find((d) => d.severity === "error")?.message;
  return detail && !record.summary.includes(detail) ? `${record.summary}: ${detail.split("\n")[0]}` : record.summary;
}

export interface RunOptions {
  /** Entry ids (`module.name`) to run. Empty or missing = all. */
  names?: string[];
  /** Dump a waveform for this run. Default: the "Waveform" checkbox. */
  waves?: boolean;
  /** Open the waveform when the run ends. */
  openWaveform?: boolean;
  /** Fix cocotb's random seed to reproduce a run. */
  seed?: number;
}

/** Runs cocotb tests. Resolves with the record, or null when nothing ran (busy, no project, error). */
export async function runTests(opts: RunOptions = {}): Promise<RunRecord | null> {
  const root = getProjectRoot();
  if (!root || isBusy()) return null;
  const ids = opts.names && opts.names.length > 0 ? opts.names : null;
  const waves = opts.waves ?? testsStore.get().waves;
  const { runId } = begin("cocotb", ids, (e) => markQueued(e, ids));
  let record: RunRecord;
  try {
    await saveAll();
    record = await testsBridge.run({ root, names: ids ?? [], waves, runId, ...(opts.seed !== undefined ? { seed: opts.seed } : {}) });
  } catch (e) {
    testsStore.set((s) => ({ ...s, run: null, entries: clearPending(s.entries), banner: e instanceof Error ? e.message : String(e) }));
    return null;
  }
  const action = waveformActionFor(record);
  const seed = parseResults(record.metrics).find((r) => r.seed !== undefined)?.seed ?? null;
  testsStore.set((s) => ({
    ...s,
    run: null,
    entries: applyCocotbRecord(s.entries, record),
    banner: failureBanner(record),
    lastWaves: action ? { path: action.path, ids } : null,
    seed,
  }));
  publish(record);
  void refreshTree();
  for (const l of [...finished]) l(record);
  if (opts.openWaveform && action) openWaveform(action.path);
  return record;
}

/** Runs the cocotb tests whose last result was a failure. */
export function runFailedTests(opts: Omit<RunOptions, "names"> = {}): Promise<RunRecord | null> {
  const ids = failedIds(testsStore.get().entries);
  return ids.length === 0 ? Promise.resolve(null) : runTests({ ...opts, names: ids });
}

/** Runs the plain `[sim]` testbench (one entry), optionally collecting coverage (Verilator only). */
export async function runSimEntry(opts: { coverage?: boolean } = {}): Promise<RunRecord | null> {
  const root = getProjectRoot();
  if (!root || isBusy()) return null;
  const { runId } = begin("sim", [SIM_ID], (e) => markSimRunning(e));
  let record: RunRecord;
  try {
    await saveAll();
    record = await testsBridge.runSim({ root, coverage: opts.coverage ?? false, runId });
  } catch (e) {
    testsStore.set((s) => ({ ...s, run: null, entries: clearPending(s.entries), banner: e instanceof Error ? e.message : String(e) }));
    return null;
  }
  testsStore.set((s) => ({ ...s, run: null, entries: applySimRecord(s.entries, record), banner: null }));
  publish(record);
  void refreshTree();
  for (const l of [...finished]) l(record);
  return record;
}

/** Stops the run in progress. The core kills its whole process tree. */
export async function cancelTests(): Promise<void> {
  const run = testsStore.get().run;
  if (!run || run.cancelling) return;
  testsStore.set((s) => (s.run ? { ...s, run: { ...s.run, cancelling: true } } : s));
  try {
    await testsBridge.cancel(run.runId);
  } catch {
    /* the run's own result reports what happened */
  }
}

/** Newest coverage report of the open project (null when no simulation collected coverage). */
export async function loadCoverage(): Promise<CoverageReport | null> {
  const root = getProjectRoot();
  return root ? testsBridge.coverage(root) : null;
}

// ---- entry actions ---------------------------------------------------------------------

/** Opens the editor at the failure of `entry`, or at its declaration. */
export async function openFailure(entry: TestEntry): Promise<void> {
  const file = entry.failFile ?? entry.file;
  if (!file) return;
  await openFile(file, { line: entry.failLine ?? entry.line ?? 1 });
}

/** The waveform of the last run when it covers `entry`; for the plain testbench, its latest sim run. */
export function waveformFor(entry: TestEntry): { path: string } | null {
  if (entry.kind === "sim") {
    const action = waveformActionFor(runsStore.get().latest["sim"]);
    return action ? { path: action.path } : null;
  }
  const w = testsStore.get().lastWaves;
  return w && (w.ids === null || w.ids.includes(entry.id)) ? { path: w.path } : null;
}

export function openWaveformFor(entry: TestEntry): boolean {
  const w = waveformFor(entry);
  if (!w) return false;
  openWaveform(w.path);
  return true;
}

/** Reruns one test with a waveform dump (for this run only) and opens the waveform when done. */
export function runWithWaveform(entry: TestEntry): Promise<RunRecord | null> {
  return runTests({ names: [entry.id], waves: true, openWaveform: true });
}

/** Test helper: forget everything (a new test starts from an empty explorer). */
export function resetTestsState(): void {
  listToken++;
  testsStore.set(initial());
}

// ---- wiring ----------------------------------------------------------------------------

/**
 * Subscribes the explorer to its event stream, the open project and the toolbar's runs.
 * Returns the cleanup. The feature's `init` calls it (only inside Tauri).
 */
export function startTests(): () => void {
  let lastRoot: string | null = null;
  const onProject = () => {
    const root = getProjectRoot();
    if (root === lastRoot) return;
    lastRoot = root;
    testsStore.set((s) => ({ ...initial(), waves: s.waves }));
    void refreshTests();
  };
  const offProject = projectStore.subscribe(onProject);
  onProject();

  // The toolbar's Sim button runs the same testbench: show its result in the plain-testbench entry.
  const offSim = onRunFinished((record) => {
    if (record.op !== "sim") return;
    testsStore.set((s) => (s.run ? s : { ...s, entries: applySimRecord(s.entries, record) }));
  });

  let offEvents: (() => void) | undefined;
  let stopped = false;
  void testsBridge.onEvent(handleTestsEvent).then((off) => (stopped ? off() : (offEvents = off)));
  return () => {
    stopped = true;
    offProject();
    offSim();
    offEvents?.();
  };
}
