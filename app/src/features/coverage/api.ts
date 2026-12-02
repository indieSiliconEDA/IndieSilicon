// Public API of the coverage feature. Coverage comes from a simulation run with coverage on
// (`indie sim --coverage`, Verilator only): `runs/sim/<ts>/coverage.json`. This module loads the
// newest one, keeps a "show coverage" switch, and answers "what is the coverage of this file".
// Other features (the project tree, the editor gutter) use only this file.
//
//   coverageStore / useCoverage(select)   the report and the switch
//   useCoverageBadge(path)                "88.9%" for the project tree, or null
//   fileCoverage(path)                    hit and missed lines of a file, for the gutter
//   toggleCoverage() / setCoverageShown() show or hide the marks and the percentages
//   runCoverage()                         runs the simulation with coverage, then shows it

import { pathKey } from "../../core/paths.ts";
import { createStore, safeStorage, useStore } from "../../core/store.ts";
import { getProjectRoot, projectStore } from "../project/api.ts";
import { onRunFinished } from "../runs/api.ts";
import { loadCoverage, onTestsFinished, runSimEntry, testsStore } from "../tests/api.ts";
import type { CoverageReport } from "../tests/api.ts";

export type { CoverageReport } from "../tests/api.ts";

const SHOWN_KEY = "indie.coverage.shown";

export interface CoverageState {
  report: CoverageReport | null;
  /** Coverage is shown in the editor gutter and the project tree. */
  shown: boolean;
  loading: boolean;
  /** Why there is no report, or why the last coverage run failed. */
  message: string | null;
}

export const coverageStore = createStore<CoverageState>({
  report: null,
  shown: safeStorage.get(SHOWN_KEY) === "1",
  loading: false,
  message: null,
});

export function useCoverage<S>(select: (s: CoverageState) => S): S {
  return useStore(coverageStore, select);
}

// ---- lookup ----------------------------------------------------------------------------

export interface FileMarks {
  line_pct: number;
  /** 1-based lines that were hit / never hit. */
  hit: number[];
  miss: number[];
}

let indexed: { report: CoverageReport; byKey: Map<string, FileMarks> } | null = null;

function index(report: CoverageReport): Map<string, FileMarks> {
  if (indexed?.report !== report) {
    indexed = { report, byKey: new Map(report.files.map((f) => [pathKey(f.path), f])) };
  }
  return indexed.byKey;
}

/** Coverage of `path` while coverage is shown, else null. Works with either slash style. */
export function fileCoverage(path: string): FileMarks | null {
  const { report, shown } = coverageStore.get();
  return shown && report ? (index(report).get(pathKey(path)) ?? null) : null;
}

export function formatPct(pct: number): string {
  return `${pct.toFixed(1)}%`;
}

/** `88.9%` for a file of the project tree; null when it has no coverage or coverage is hidden. */
export function useCoverageBadge(path: string): { text: string; pct: number } | null {
  const pct = useStore(coverageStore, (s) => {
    if (!s.shown || !s.report) return null;
    return index(s.report).get(pathKey(path))?.line_pct ?? null;
  });
  return pct === null ? null : { text: formatPct(pct), pct };
}

/** Calls `cb` whenever the report or the switch changes. Returns the unsubscribe. */
export function subscribeCoverage(cb: () => void): () => void {
  return coverageStore.subscribe(cb);
}

// ---- loading and switching --------------------------------------------------------------

const NO_COVERAGE = 'No coverage yet. Run the simulation with coverage (Verilator only: set simulator = "verilator" in [sim]).';

/** Reads the newest coverage report of the open project from disk. */
export async function reloadCoverage(): Promise<CoverageReport | null> {
  if (!getProjectRoot()) {
    coverageStore.set((s) => ({ ...s, report: null, loading: false, message: null }));
    return null;
  }
  coverageStore.set((s) => ({ ...s, loading: true }));
  try {
    const report = await loadCoverage();
    coverageStore.set((s) => ({ ...s, report, loading: false, message: report ? null : NO_COVERAGE }));
    return report;
  } catch (e) {
    coverageStore.set((s) => ({ ...s, loading: false, message: e instanceof Error ? e.message : String(e) }));
    return null;
  }
}

export function setCoverageShown(on: boolean): void {
  safeStorage.set(SHOWN_KEY, on ? "1" : "0");
  coverageStore.set((s) => ({ ...s, shown: on }));
}

/** Shows or hides the gutter marks and the percentages. Turning it on loads the newest report. */
export async function toggleCoverage(): Promise<void> {
  const turnOn = !coverageStore.get().shown;
  setCoverageShown(turnOn);
  if (turnOn) await reloadCoverage();
}

/** Runs the simulation with coverage collected, then shows the result. */
export async function runCoverage(): Promise<void> {
  coverageStore.set((s) => ({ ...s, message: null }));
  const record = await runSimEntry({ coverage: true });
  if (!record) {
    // It could not run at all (Icarus, no Verilator, a run already going): the explorer holds the reason.
    const why = testsStore.get().banner;
    if (why) coverageStore.set((s) => ({ ...s, message: why }));
    return;
  }
  if (!hasCoverage(record)) {
    const why = record.diagnostics.find((d) => d.severity === "error")?.message ?? "";
    coverageStore.set((s) => ({ ...s, message: why ? `${record.summary}: ${why}` : record.summary }));
    return;
  }
  setCoverageShown(true);
  await reloadCoverage();
}

/** Did this run collect coverage? (`metrics.coverage`, or a `coverage.json` artifact). */
export function hasCoverage(record: { metrics: Record<string, unknown>; artifacts: string[] }): boolean {
  return record.metrics["coverage"] !== undefined || record.artifacts.some((a) => /coverage\.json$/i.test(a));
}

/**
 * Keeps the report in step with the project and with runs: a new project clears it, a finished
 * simulation that collected coverage reloads it (also the toolbar's Sim button, and `[sim] coverage = true`).
 */
export function startCoverage(): () => void {
  let lastRoot: string | null = null;
  const onProject = () => {
    const root = getProjectRoot();
    if (root === lastRoot) return;
    lastRoot = root;
    coverageStore.set((s) => ({ ...s, report: null, message: null }));
    // Only look when the user asked to see coverage; otherwise the first toggle loads it.
    if (root && coverageStore.get().shown) void reloadCoverage();
  };
  const offProject = projectStore.subscribe(onProject);
  onProject();
  const onFinished = (record: { op: string; metrics: Record<string, unknown>; artifacts: string[] }) => {
    if (record.op === "sim" && hasCoverage(record)) void reloadCoverage();
  };
  const offRuns = onRunFinished(onFinished);
  const offTests = onTestsFinished(onFinished);
  return () => {
    offProject();
    offRuns();
    offTests();
  };
}
