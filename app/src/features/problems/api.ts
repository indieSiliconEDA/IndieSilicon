// Public API of the problems feature. Problems are the diagnostics of the most recent run
// of each operation (lint, sim, synth), so fixing a file and re-running Lint clears the
// lint problems without losing the synth warnings.

import { useSyncExternalStore } from "react";

import { resolveAgainst } from "../../core/paths.ts";
import { createStore } from "../../core/store.ts";
import type { Diagnostic, RunRecord } from "../../ipc/index.ts";
import { openFile } from "../editor/api.ts";
import { getProjectRoot } from "../project/api.ts";
import { runsStore } from "../runs/api.ts";

export interface Problem extends Diagnostic {
  /** Stable within one set of runs; used as a React key. */
  id: string;
  /** The operation that produced it (`lint`, `sim`, `synth`). */
  op: string;
}

const RANK = { error: 0, warning: 1, note: 2 } as const;

/**
 * Problems that do not come from a run: live diagnostics of the language server (2E), keyed by
 * source. They are shown next to the run problems and never cleared by "Clear".
 */
const liveStore = createStore<Record<string, Diagnostic[]>>({});

/** Replaces the live problems of `source` (an empty list removes them). */
export function setLiveProblems(source: string, diagnostics: Diagnostic[]): void {
  liveStore.set((s) => {
    if (diagnostics.length === 0 && !(source in s)) return s;
    const next = { ...s };
    if (diagnostics.length === 0) delete next[source];
    else next[source] = diagnostics;
    return next;
  });
}

export function collectProblems(latest: Record<string, RunRecord>, live: Record<string, Diagnostic[]> = {}): Problem[] {
  const out: Problem[] = [];
  for (const [op, record] of Object.entries(latest)) {
    record.diagnostics.forEach((d, i) => out.push({ ...d, op, id: `${op}:${record.started}:${i}` }));
  }
  for (const [source, list] of Object.entries(live)) {
    list.forEach((d, i) => out.push({ ...d, op: source, id: `${source}:live:${i}` }));
  }
  return out.sort(
    (a, b) =>
      RANK[a.severity] - RANK[b.severity] ||
      (a.file ?? "").localeCompare(b.file ?? "") ||
      (a.line ?? 0) - (b.line ?? 0) ||
      (a.column ?? 0) - (b.column ?? 0),
  );
}

let memo: { latest: Record<string, RunRecord>; live: Record<string, Diagnostic[]>; problems: Problem[] } | null = null;

/** Current problems. The same array is returned until a run changes them. */
export function getProblems(): Problem[] {
  const latest = runsStore.get().latest;
  const live = liveStore.get();
  if (!memo || memo.latest !== latest || memo.live !== live) memo = { latest, live, problems: collectProblems(latest, live) };
  return memo.problems;
}

export function subscribeProblems(cb: () => void): () => void {
  const offRuns = runsStore.subscribe(cb);
  const offLive = liveStore.subscribe(cb);
  return () => {
    offRuns();
    offLive();
  };
}

export function useProblems(): Problem[] {
  return useSyncExternalStore(subscribeProblems, getProblems, getProblems);
}

export function countBySeverity(problems: Problem[]): { error: number; warning: number; note: number } {
  const c = { error: 0, warning: 0, note: 0 };
  for (const p of problems) c[p.severity]++;
  return c;
}

export function openProblem(problem: Problem): void {
  const root = getProjectRoot();
  if (!problem.file || !root) return;
  void openFile(resolveAgainst(root, problem.file), { line: problem.line, column: problem.column });
}
