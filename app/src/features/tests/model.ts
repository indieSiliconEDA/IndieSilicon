// The Test Explorer's data model: pure functions from a listing, streamed output lines and run
// records to the entries the tree shows. No React, no IPC, so it is unit tested directly.

import type { Diagnostic, RunRecord } from "../../ipc/index.ts";
import { parseResults } from "./parse.ts";
import { FAILING } from "./types.ts";
import type { Phase, TestResult, TestsListing } from "./types.ts";

/** Id of the plain-testbench entry. */
export const SIM_ID = "sim";

export interface TestEntry {
  /** `module.name` for a cocotb test, `sim` for the plain testbench. */
  id: string;
  kind: "cocotb" | "sim";
  /** Python module (empty for the plain testbench). */
  module: string;
  name: string;
  /** Where the test is declared. */
  file?: string;
  line?: number;
  skip: boolean;
  expectFail: boolean;
  parametrized: boolean;
  phase: Phase;
  durationMs?: number;
  /** Failure message (cocotb), or the run summary of a failed plain testbench. */
  message?: string;
  traceback?: string;
  /** Where it failed; falls back to the declaration. */
  failFile?: string;
  failLine?: number;
  seed?: number;
  /** A test that came from a run but not from discovery (aliased or generated tests). */
  dynamic?: boolean;
}

const RESULT_KEYS = ["durationMs", "message", "traceback", "failFile", "failLine", "seed"] as const;

function withoutResult(e: TestEntry, phase: Phase): TestEntry {
  const next = { ...e, phase };
  for (const k of RESULT_KEYS) delete next[k];
  return next;
}

/** Entries for a listing. Results of entries that still exist are kept (a refresh must not forget a run). */
export function buildEntries(listing: TestsListing | null, previous: readonly TestEntry[] = []): TestEntry[] {
  if (!listing) return [];
  const old = new Map(previous.map((e) => [e.id, e]));
  const out: TestEntry[] = [];
  for (const t of listing.cocotb?.tests ?? []) {
    const id = `${t.module}.${t.name}`;
    const before = old.get(id);
    const fresh: TestEntry = {
      id,
      kind: "cocotb",
      module: t.module,
      name: t.name,
      file: t.file,
      line: t.line,
      skip: t.skip,
      expectFail: t.expect_fail,
      parametrized: t.parametrized,
      phase: t.skip ? "skip" : "idle",
    };
    // Keep the last result, but take declaration facts from the fresh listing.
    out.push(carry(fresh, before));
  }
  if (listing.sim) {
    const before = old.get(SIM_ID);
    const fresh: TestEntry = {
      id: SIM_ID,
      kind: "sim",
      module: "",
      name: listing.sim.top,
      skip: false,
      expectFail: false,
      parametrized: false,
      phase: "idle",
    };
    out.push(carry(fresh, before));
  }
  // Tests a run found that discovery could not see stay visible until the next refresh drops them.
  for (const e of previous) if (e.dynamic && !out.some((o) => o.id === e.id)) out.push(e);
  return out;
}

/** A refreshed entry keeps the last result of its predecessor (unless that was still pending). */
function carry(fresh: TestEntry, before: TestEntry | undefined): TestEntry {
  if (!before || fresh.skip || before.phase === "queued" || before.phase === "running") return fresh;
  const next: TestEntry = { ...fresh, phase: before.phase };
  for (const k of RESULT_KEYS) if (before[k] !== undefined) Object.assign(next, { [k]: before[k] });
  return next;
}

/** Marks the selected cocotb entries (`ids`, or all when null) as waiting for a run. */
export function markQueued(entries: TestEntry[], ids: readonly string[] | null): TestEntry[] {
  return entries.map((e) => (e.kind === "cocotb" && !e.skip && (ids === null || ids.includes(e.id)) ? withoutResult(e, "queued") : e));
}

/** Marks the plain testbench as running. */
export function markSimRunning(entries: TestEntry[]): TestEntry[] {
  return entries.map((e) => (e.id === SIM_ID ? withoutResult(e, "running") : e));
}

const RUNNING_LINE = /cocotb\.regression\s+running\s+(\S+)\s+\(\d+\/\d+\)/;
const DONE_LINE = /cocotb\.regression\s+(\S+)\s+(passed|failed|skipped)\b/;

/** The entry id of a cocotb test name as it appears in the log (`mod.name` or `mod.name/p=1`). */
const baseId = (printed: string) => printed.split("/")[0]!;

/**
 * Updates entries from one line of cocotb's log while the run is going. cocotb prints
 * `running <module>.<name> (i/n)` before a test and `<module>.<name> passed|failed` after it;
 * the definitive result still comes from `results.xml` when the run ends.
 */
export function applyLine(entries: TestEntry[], text: string): TestEntry[] {
  const running = RUNNING_LINE.exec(text);
  if (running) {
    const id = baseId(running[1]!);
    return entries.map((e) => (e.id === id && e.kind === "cocotb" ? { ...e, phase: "running" } : e));
  }
  const done = DONE_LINE.exec(text);
  if (done) {
    const id = baseId(done[1]!);
    const phase: Phase = done[2] === "passed" ? "pass" : done[2] === "failed" ? "fail" : "skip";
    // One failing variant fails the entry; a later passing variant must not hide it.
    return entries.map((e) => (e.id === id && e.kind === "cocotb" ? { ...e, phase: e.phase === "fail" && phase === "pass" ? "fail" : phase } : e));
  }
  return entries;
}

const WORST: Record<Phase, number> = { error: 5, fail: 4, pass: 3, skip: 2, running: 1, queued: 1, idle: 0 };

/** Folds the results of one entry (several when it is parametrized) into one set of fields. */
function fold(base: TestEntry, results: readonly TestResult[]): TestEntry {
  let phase: Phase = "skip";
  let first: TestResult | undefined;
  let seconds = 0;
  for (const r of results) {
    seconds += r.duration_s;
    const p: Phase = r.status;
    if (WORST[p] > WORST[phase]) phase = p;
    if (!first && FAILING.includes(p)) first = r;
  }
  const shown = first ?? results[0]!;
  const next = withoutResult(base, phase);
  next.durationMs = Math.round(seconds * 1000);
  if (shown.seed !== undefined) next.seed = shown.seed;
  if (FAILING.includes(phase) || phase === "skip") {
    if (shown.message) next.message = shown.message;
  }
  if (FAILING.includes(phase)) {
    if (shown.traceback) next.traceback = shown.traceback;
    next.failFile = shown.file ?? base.file;
    next.failLine = shown.line ?? base.line;
  }
  return next;
}

/**
 * Applies the finished record of a cocotb run. Entries that were queued but have no result
 * (a build failure, a cancelled run) go back to `idle`. Results with no matching discovered test
 * are added as `dynamic` entries.
 */
export function applyCocotbRecord(entries: TestEntry[], record: RunRecord): TestEntry[] {
  const results = parseResults(record.metrics);
  const byId = new Map<string, TestResult[]>();
  for (const r of results) {
    const id = `${r.module}.${baseId(r.name)}`;
    byId.set(id, [...(byId.get(id) ?? []), r]);
  }
  const out = entries.map((e) => {
    const rs = e.kind === "cocotb" ? byId.get(e.id) : undefined;
    if (rs) {
      byId.delete(e.id);
      return fold(e, rs);
    }
    return e.phase === "queued" || e.phase === "running" ? withoutResult(e, e.skip ? "skip" : "idle") : e;
  });
  for (const [id, rs] of byId) {
    const first = rs[0]!;
    const base: TestEntry = {
      id,
      kind: "cocotb",
      module: first.module,
      name: baseId(first.name),
      skip: false,
      expectFail: false,
      parametrized: rs.length > 1,
      phase: "idle",
      dynamic: true,
    };
    out.push(fold(base, rs));
  }
  return out;
}

/** The first error with a location (the testbench's own `$error` or a compile error). */
function firstLocated(diags: readonly Diagnostic[]): Diagnostic | undefined {
  return diags.find((d) => d.severity === "error" && d.file) ?? diags.find((d) => d.file);
}

/** Applies the finished record of the plain testbench run (`op: sim`). */
export function applySimRecord(entries: TestEntry[], record: RunRecord): TestEntry[] {
  const cancelled = record.commands.some((c) => c.cancelled);
  return entries.map((e) => {
    if (e.id !== SIM_ID) return e;
    if (cancelled) return withoutResult(e, "idle");
    const next = withoutResult(e, record.ok ? "pass" : "fail");
    next.durationMs = record.duration_ms;
    if (!record.ok) {
      const at = firstLocated(record.diagnostics);
      next.message = (at ?? record.diagnostics.find((d) => d.severity === "error"))?.message ?? record.summary;
      if (at?.file) {
        next.failFile = at.file;
        if (at.line) next.failLine = at.line;
      }
    }
    return next;
  });
}

/** Resets queued/running entries after a run that never produced a record (it could not start). */
export function clearPending(entries: TestEntry[]): TestEntry[] {
  return entries.map((e) => (e.phase === "queued" || e.phase === "running" ? withoutResult(e, e.skip ? "skip" : "idle") : e));
}

export interface Summary {
  total: number;
  passed: number;
  failed: number;
  skipped: number;
  running: number;
}

export function summarize(entries: TestEntry[]): Summary {
  const s: Summary = { total: entries.length, passed: 0, failed: 0, skipped: 0, running: 0 };
  for (const e of entries) {
    if (e.phase === "pass") s.passed++;
    else if (FAILING.includes(e.phase)) s.failed++;
    else if (e.phase === "skip") s.skipped++;
    else if (e.phase === "running" || e.phase === "queued") s.running++;
  }
  return s;
}

/** Ids of the cocotb entries whose last result was a failure. */
export function failedIds(entries: TestEntry[]): string[] {
  return entries.filter((e) => e.kind === "cocotb" && FAILING.includes(e.phase)).map((e) => e.id);
}

/** `1.2 s` / `340 ms` / `<1 ms` for a duration. */
export function formatDuration(ms: number | undefined): string {
  if (ms === undefined) return "";
  if (ms < 1) return "<1 ms";
  if (ms < 1000) return `${Math.round(ms)} ms`;
  return `${(ms / 1000).toFixed(ms < 10000 ? 2 : 1)} s`;
}
