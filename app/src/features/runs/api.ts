// Public API of the runs feature: start, cancel and observe operations (lint, sim, synth).
// The Rust side streams core events tagged with a run id; this module folds them into the
// `runsStore` that the Output panel, Problems panel and status bar read.

import { showBottomPanel } from "../../core/layout.ts";
import { createStore, useStore } from "../../core/store.ts";
import { api } from "../../ipc/index.ts";
import type { CoreEvent, OpName, RunFinishedPayload, RunRecord } from "../../ipc/index.ts";
import { getProjectRoot } from "../project/api.ts";

export type OutputKind = "stdout" | "stderr" | "command" | "info";

export interface OutputLine {
  id: number;
  kind: OutputKind;
  text: string;
}

export interface RunsState {
  /** The run in progress, if any. */
  current: { runId: string; op: OpName; cancelling: boolean } | null;
  /** Output of the current or most recent run. */
  lines: OutputLine[];
  /** How many old lines were dropped to stay under MAX_LINES. */
  dropped: number;
  /** Most recent record per operation (`lint`, `sim`, `synth`). Feeds the Problems panel. */
  latest: Record<string, RunRecord>;
  /** Most recent finished run of any operation, or the error that stopped one from running. */
  last: { op: string; record?: RunRecord; error?: string } | null;
}

/** Output lines kept; the full log is always in the run directory. */
export const MAX_LINES = 5000;

export const runsStore = createStore<RunsState>({ current: null, lines: [], dropped: 0, latest: {}, last: null });

export function useRuns<S>(select: (s: RunsState) => S): S {
  return useStore(runsStore, select);
}

export function isRunning(): boolean {
  return runsStore.get().current !== null;
}

/** Hooks awaited before an operation starts, e.g. the editor saving dirty files. */
const beforeRun = new Set<() => Promise<void> | void>();

export function addBeforeRunHook(hook: () => Promise<void> | void): () => void {
  beforeRun.add(hook);
  return () => beforeRun.delete(hook);
}

/** Called with every finished record (also cancelled and failed ones). */
const finishedListeners = new Set<(record: RunRecord) => void>();

export function onRunFinished(cb: (record: RunRecord) => void): () => void {
  finishedListeners.add(cb);
  return () => finishedListeners.delete(cb);
}

// ---- output batching: a chatty simulation must not re-render the panel per line ----

let nextLineId = 1;
let pending: OutputLine[] = [];
let flushTimer: ReturnType<typeof setTimeout> | null = null;

/** `path` relative to the open project (e.g. `runs\sim\20261126-183848`), else unchanged. */
export function projectRelative(path: string, root: string | null = getProjectRoot()): string {
  if (!root) return path;
  const sep = root.includes("\\") ? "\\" : "/";
  const base = root.endsWith(sep) ? root : root + sep;
  if (path.toLowerCase() === root.toLowerCase()) return ".";
  return path.toLowerCase().startsWith(base.toLowerCase()) ? path.slice(base.length) : path;
}

/**
 * A readable echo of a tool command: the program's name instead of its install path
 * (`iverilog`, not `C:\iverilog\bin\iverilog.exe`) and project paths made relative.
 * The exact command is always in the run's `run.json` and `log.txt`.
 */
export function shortCommand(argv: string[], root: string | null = getProjectRoot()): string {
  if (argv.length === 0) return "";
  const program = (argv[0].split(/[\\/]/).pop() ?? argv[0]).replace(/\.exe$/i, "");
  let args = argv.slice(1);
  if (root) {
    const sep = root.includes("\\") ? "\\" : "/";
    const base = root.endsWith(sep) ? root : root + sep;
    // Paths can be glued to a flag (`-oF:\proj\runs\...`), so replace inside each argument.
    const re = new RegExp(base.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "gi");
    args = args.map((a) => a.replace(re, ""));
  }
  return [program, ...args].join(" ");
}

function lineFor(event: CoreEvent): OutputLine | null {
  switch (event.event) {
    case "run_started":
      return { id: nextLineId++, kind: "info", text: `[indie] ${event.op} started, output folder ${projectRelative(event.run_dir)}` };
    case "command":
      return { id: nextLineId++, kind: "command", text: `$ [${event.backend}] ${shortCommand(event.argv)}` };
    case "line":
      return { id: nextLineId++, kind: event.stream, text: event.text };
  }
}

/** Moves buffered lines into the store. Called on a timer, and directly when a run ends. */
export function flushOutput(): void {
  if (flushTimer !== null) {
    clearTimeout(flushTimer);
    flushTimer = null;
  }
  if (pending.length === 0) return;
  const batch = pending;
  pending = [];
  runsStore.set((s) => {
    let lines = s.lines.concat(batch);
    let dropped = s.dropped;
    if (lines.length > MAX_LINES) {
      dropped += lines.length - MAX_LINES;
      lines = lines.slice(lines.length - MAX_LINES);
    }
    return { ...s, lines, dropped };
  });
}

function pushLine(line: OutputLine | null): void {
  if (!line) return;
  pending.push(line);
  if (flushTimer === null) flushTimer = setTimeout(flushOutput, 40);
}

/** Folds one streamed core event into the output. Events of other runs are ignored. */
export function handleRunEvent(runId: string, event: CoreEvent): void {
  if (runsStore.get().current?.runId !== runId) return;
  pushLine(lineFor(event));
}

/** Records the end of a run. Idempotent per run id. */
export function handleRunFinished(payload: RunFinishedPayload): void {
  const current = runsStore.get().current;
  if (!current || current.runId !== payload.run_id) {
    // A run started elsewhere (an autopilot step): the stages update, the live output is left alone.
    const record = payload.run_id === "autopilot" ? payload.record : undefined;
    if (record) {
      runsStore.set((s) => ({ ...s, latest: { ...s.latest, [record.op]: record }, last: { op: record.op, record } }));
      for (const l of [...finishedListeners]) l(record);
    }
    return;
  }
  flushOutput();
  const { record, error } = payload;
  if (record) {
    const verdict = record.ok ? "ok" : cancelledOf(record) ? "cancelled" : "failed";
    pushLine({ id: nextLineId++, kind: "info", text: `[indie] ${record.op} ${verdict}: ${record.summary}` });
    // Say where the outputs are: all of a run's files live in its folder inside the project.
    pushLine({ id: nextLineId++, kind: "info", text: `[indie] files in ${projectRelative(record.run_dir)} (log.txt, run.json)` });
    for (const a of record.artifacts) {
      pushLine({ id: nextLineId++, kind: "info", text: `[indie]   -> ${projectRelative(a)}` });
    }
  } else if (error) {
    pushLine({ id: nextLineId++, kind: "stderr", text: `[indie] ${current.op} could not run: ${error}` });
  }
  flushOutput();
  runsStore.set((s) => ({
    ...s,
    current: null,
    latest: record ? { ...s.latest, [record.op]: record } : s.latest,
    last: record ? { op: record.op, record } : { op: current.op, error },
  }));
  if (record) for (const l of [...finishedListeners]) l(record);
}

export function cancelledOf(record: RunRecord): boolean {
  return record.commands.some((c) => c.cancelled);
}

let runCounter = 0;

/** Starts an operation. Resolves when it has ended (never rejects; errors land in `last`). */
export async function startOp(op: OpName): Promise<void> {
  if (isRunning() || !getProjectRoot()) return;
  const runId = `run-${Date.now().toString(36)}-${++runCounter}`;
  // Claim the slot before awaiting hooks so a double click cannot start two runs.
  runsStore.set((s) => ({ ...s, current: { runId, op, cancelling: false }, lines: [], dropped: 0 }));
  pending = [];
  showBottomPanel("logs");
  try {
    for (const hook of [...beforeRun]) await hook();
    const record = await api.runOp(op, runId);
    // The finished event normally arrives first; this is the fallback if it did not.
    await new Promise((r) => setTimeout(r, 150));
    handleRunFinished({ run_id: runId, record });
  } catch (e) {
    handleRunFinished({ run_id: runId, error: e instanceof Error ? e.message : String(e) });
  }
}

/** Asks the running operation to stop. Its process tree is killed by the core. */
export async function cancelCurrent(): Promise<void> {
  const current = runsStore.get().current;
  if (!current || current.cancelling) return;
  runsStore.set((s) => (s.current ? { ...s, current: { ...s.current, cancelling: true } } : s));
  try {
    await api.cancelOp(current.runId);
  } catch {
    /* the run's own result reports what happened */
  }
}

export function clearOutput(): void {
  pending = [];
  runsStore.set((s) => ({ ...s, lines: [], dropped: 0 }));
}

/** Forgets the diagnostics of all runs (the Problems panel "Clear" button). */
export function clearRecords(): void {
  runsStore.set((s) => ({ ...s, latest: {} }));
}
