// Public API of the waveform feature. Other features open waveforms and drive the viewer through
// this file only. It does not import React components or Monaco, so it runs in jsdom tests.
//
//   openWaveform(path)            opens (or focuses) a viewer tab for a VCD/FST of the open project
//   waveformActionFor(record)     the "Open waveform" / "Open counterexample" button for a run
//   addIdentifierToWaveform(name) "Add to waveform" for an identifier in the editor
//   getView(tabId)                the WaveformControl of an open tab (addSignals, setCursor, ...)

import { baseName, normalizePath, pathKey, relativeTo, resolveAgainst } from "../../core/paths.ts";
import { createStore, useStore } from "../../core/store.ts";
import { activateTab, openTab, tabsStore } from "../../core/tabs.ts";
import type { RunRecord } from "../../ipc/index.ts";
import { getProjectRoot } from "../project/api.ts";
import { runsStore } from "../runs/api.ts";
import type { WaveformControl } from "./control.ts";
import { waveformBridge } from "./bridge.ts";
import type { WaveformFile } from "./bridge.ts";

export type { WaveformControl } from "./control.ts";
export type { WaveformFile } from "./bridge.ts";

/** Tab kind of the viewer. */
export const WAVEFORM_TAB_KIND = "waveform";

export const tabIdFor = (path: string) => `waveform:${pathKey(path)}`;

// ---- which files are waveforms ---------------------------------------------------------

const isWaveFile = (p: string) => /\.(vcd|fst)$/i.test(p);

/** The VCD/FST files a run produced, best first (`waves.fst` before `waves.vcd`, then the rest). */
export function waveformArtifacts(record: RunRecord): string[] {
  const rank = (p: string) => {
    const n = baseName(p).toLowerCase();
    return n === "waves.fst" ? 0 : n === "waves.vcd" ? 1 : n === "dump.vcd" ? 2 : 3;
  };
  return record.artifacts.filter(isWaveFile).sort((a, b) => rank(a) - rank(b));
}

/** `metrics.tasks[]` of a formal run, as far as we read it. */
interface FormalTask {
  verdict?: string;
  traces?: string[];
}

/** The trace of the first failing formal task, as an absolute path, if the record has one. */
function counterexampleOf(record: RunRecord): string | null {
  const tasks = record.metrics["tasks"];
  if (!Array.isArray(tasks)) return null;
  for (const t of tasks as FormalTask[]) {
    if (t?.verdict !== "fail" || !Array.isArray(t.traces)) continue;
    const trace = t.traces.find((x) => typeof x === "string" && isWaveFile(x));
    if (trace) return resolveAgainst(record.run_dir, trace);
  }
  return null;
}

export interface WaveformAction {
  label: string;
  path: string;
}

/**
 * The button a run record gets: "Open counterexample" for a failed formal run, otherwise "Open
 * waveform" when the run left a VCD/FST (sim, test). Null when it has none.
 */
export function waveformActionFor(record: RunRecord | null | undefined): WaveformAction | null {
  if (!record) return null;
  if (record.op === "formal" && !record.ok) {
    const cex = counterexampleOf(record) ?? waveformArtifacts(record)[0];
    if (cex) return { label: "Open counterexample", path: cex };
  }
  const first = waveformArtifacts(record)[0];
  if (!first) return null;
  return { label: record.op === "formal" ? "Open trace" : "Open waveform", path: first };
}

// ---- open viewers ----------------------------------------------------------------------

/** What a mounted viewer tab publishes so that other features can drive it. */
export interface WaveformView {
  tabId: string;
  file: WaveformFile;
  control: WaveformControl;
  /** Resolves once the file is loaded in Surfer (rejects when loading fails). */
  loaded: Promise<void>;
}

export interface WaveformsState {
  views: Record<string, WaveformView>;
  /** The viewer tab most recently shown; "Add to waveform" targets it. */
  lastTabId: string | null;
  /** A one-line message for the user, shown in the viewer's toolbar. */
  notice: { tabId: string; text: string; error: boolean } | null;
}

export const waveformsStore = createStore<WaveformsState>({ views: {}, lastTabId: null, notice: null });

export function useWaveforms<S>(select: (s: WaveformsState) => S): S {
  return useStore(waveformsStore, select);
}

export function getView(tabId: string): WaveformView | undefined {
  return waveformsStore.get().views[tabId];
}

/** Called by the viewer tab once its control exists. Returns the function that unpublishes it. */
export function publishView(view: WaveformView): () => void {
  waveformsStore.set((s) => ({ ...s, views: { ...s.views, [view.tabId]: view } }));
  return () => {
    waveformsStore.set((s) => {
      const views = { ...s.views };
      if (views[view.tabId] === view) delete views[view.tabId];
      return { ...s, views, notice: s.notice?.tabId === view.tabId ? null : s.notice };
    });
  };
}

export function setNotice(tabId: string, text: string, error = false): void {
  waveformsStore.set((s) => ({ ...s, notice: { tabId, text, error } }));
}

export function clearNotice(): void {
  waveformsStore.set((s) => (s.notice ? { ...s, notice: null } : s));
}

/** Keeps `lastTabId` pointing at the viewer tab the user looked at last. Returns an unsubscribe. */
export function trackActiveWaveform(): () => void {
  const update = () => {
    const { tabs, activeId } = tabsStore.get();
    const active = tabs.find((t) => t.id === activeId);
    if (active?.kind === WAVEFORM_TAB_KIND && waveformsStore.get().lastTabId !== active.id) {
      waveformsStore.set((s) => ({ ...s, lastTabId: active.id }));
    }
  };
  update();
  return tabsStore.subscribe(update);
}

/** Opens a viewer tab for `path` (absolute, or relative to the project). Returns its tab id. */
export function openWaveform(path: string, title?: string): string {
  const abs = resolveAgainst(getProjectRoot() ?? "", path);
  const id = tabIdFor(abs);
  openTab({ id, kind: WAVEFORM_TAB_KIND, title: title ?? baseName(abs), params: { path: abs } });
  waveformsStore.set((s) => ({ ...s, lastTabId: id }));
  return id;
}

/** The tab "Add to waveform" should use: the last viewer shown if still open, else any open viewer. */
export function targetTabId(): string | null {
  const { tabs } = tabsStore.get();
  const open = (id: string | null) => (id && tabs.some((t) => t.id === id && t.kind === WAVEFORM_TAB_KIND) ? id : null);
  return open(waveformsStore.get().lastTabId) ?? tabs.filter((t) => t.kind === WAVEFORM_TAB_KIND).at(-1)?.id ?? null;
}

/** Resolves with the published view of `tabId` (the tab mounts a moment after `openTab`). */
export function waitForView(tabId: string, timeoutMs = 15000): Promise<WaveformView> {
  return new Promise((resolve, reject) => {
    const existing = getView(tabId);
    if (existing) return resolve(existing);
    const timer = setTimeout(() => {
      off();
      reject(new Error("The waveform viewer did not open"));
    }, timeoutMs);
    const off = waveformsStore.subscribe(() => {
      const v = getView(tabId);
      if (v) {
        clearTimeout(timer);
        off();
        resolve(v);
      }
    });
  });
}

// ---- "Add to waveform" -----------------------------------------------------------------

/** The Verilog identifier at 1-based `column` of `line`, or null. A cursor just after the last letter counts. */
export function identifierAt(line: string, column: number): string | null {
  const isId = (c: string | undefined) => c !== undefined && /[A-Za-z0-9_$]/.test(c);
  let i = Math.min(Math.max(column - 1, 0), line.length);
  if (!isId(line[i]) && isId(line[i - 1])) i -= 1;
  if (!isId(line[i])) return null;
  let start = i;
  let end = i;
  while (start > 0 && isId(line[start - 1])) start--;
  while (end < line.length && isId(line[end])) end++;
  const word = line.slice(start, end);
  return /^[A-Za-z_]/.test(word) ? word : null;
}

/** At most this many same-named signals are added at once. */
export const MAX_ADDED = 4;

/**
 * Picks which of several same-named signals to show. The names are hierarchical (`tb.dut.count`).
 * A guess, until slang (3F) can say which instance the editor's cursor is in: signals inside an
 * instance called `dut` or `uut` win, then the rest in alphabetical order.
 */
export function rankSignals(names: string[]): string[] {
  if (names.length <= 1) return names;
  const dutLike = (n: string) => n.split(".").slice(0, -1).some((s) => /^(u_?|i_?)?(dut|uut)\d*$/i.test(s));
  const preferred = names.filter(dutLike);
  return (preferred.length > 0 ? preferred : names).slice(0, MAX_ADDED);
}

export interface AddResult {
  ok: boolean;
  message: string;
  added: string[];
}

/** Where the identifier sits in the editor, when the caller knows (absolute file path, 1-based line). */
export interface IdentifierContext {
  file?: string;
  line?: number;
}

export interface SignalResolution {
  /** The waveform's own names to add; empty when nothing matched or the user cancelled. */
  names: string[];
  message?: string;
}

/**
 * Decides which of `waveNames` (the waveform's signals called `name`) an identifier means. 3F
 * registers one that asks the elaboration index; without one, `rankSignals` guesses.
 * Returning null falls back to the guess.
 */
export type SignalResolver = (req: { name: string; waveNames: string[] } & IdentifierContext) => Promise<SignalResolution | null>;

let signalResolver: SignalResolver | null = null;

/** Replaces the guess in "Add to waveform". Returns the previous resolver. */
export function setSignalResolver(r: SignalResolver | null): SignalResolver | null {
  const prev = signalResolver;
  signalResolver = r;
  return prev;
}

/**
 * Adds the signal(s) called `name` to the viewer: the last viewer shown, or, if none is open,
 * the latest run's waveform. Brings the viewer to the front.
 */
export async function addIdentifierToWaveform(name: string, context: IdentifierContext = {}): Promise<AddResult> {
  const fail = (message: string, tabId?: string): AddResult => {
    if (tabId) setNotice(tabId, message, true);
    return { ok: false, message, added: [] };
  };
  let tabId = targetTabId();
  if (!tabId) {
    const { latest, last } = runsStore.get();
    const action = waveformActionFor(last?.record) ?? waveformActionFor(latest["sim"]);
    if (!action) return fail("There is no waveform to add to. Run Sim first, then open its waveform.");
    tabId = openWaveform(action.path);
  } else {
    activateTab(tabId);
  }
  try {
    const view = await waitForView(tabId);
    await view.loaded;
    const found = await waveformBridge.findSignals(view.file, name);
    if (found.length === 0) return fail(`No signal called "${name}" in ${view.file.name}.`, tabId);
    let resolved: SignalResolution | null = null;
    if (signalResolver) {
      try {
        resolved = await signalResolver({ name, waveNames: found, ...context });
      } catch {
        resolved = null;
      }
    }
    if (resolved && resolved.names.length === 0) return fail(resolved.message ?? `No instance of "${name}" chosen.`, tabId);
    const chosen = resolved ? resolved.names : rankSignals(found);
    await view.control.addSignals(chosen);
    const skipped = found.filter((n) => !chosen.includes(n));
    const message = `Added ${chosen.join(", ")}${skipped.length > 0 ? `. Also named ${name}, not added: ${skipped.join(", ")}` : ""}${resolved?.message ? `. ${resolved.message}` : ""}`;
    setNotice(tabId, message);
    return { ok: true, message, added: chosen };
  } catch (e) {
    return fail(e instanceof Error ? e.message : String(e), tabId);
  }
}

/** Where a path sits for display: relative to the project when inside it. */
export function displayPath(path: string): string {
  const root = getProjectRoot();
  return root ? relativeTo(root, normalizePath(path)) : normalizePath(path);
}
