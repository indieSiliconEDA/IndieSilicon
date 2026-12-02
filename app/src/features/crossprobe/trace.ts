// State and actions of the Trace panel: "Show drivers" / "Show loads" for the signal under the
// editor cursor (or any signal followed from a link), and the instance chooser that comes up when
// an identifier means several instances of one module.

import { showBottomPanel } from "../../core/layout.ts";
import { createStore, useStore } from "../../core/store.ts";
import { relativeTo } from "../../core/paths.ts";
import { openFile } from "../editor/api.ts";
import { getProjectRoot } from "../project/api.ts";
import { crossprobeBridge } from "./bridge.ts";
import { ensureIndex } from "./session.ts";
import type { Connections, Link, SignalHit, SrcRef } from "./types.ts";

export const PANEL_ID = "crossprobe";

export type ChoicePurpose = "trace" | "declaration" | "waveform";

export interface Choice {
  purpose: ChoicePurpose;
  title: string;
  hits: SignalHit[];
}

export type Focus = "drivers" | "loads";

export interface TraceState {
  choice: Choice | null;
  signal: SignalHit | null;
  connections: Connections | null;
  loading: boolean;
  error: string | null;
  focus: Focus;
  /** Paths shown before the current one, for Back. */
  history: string[];
}

export const traceStore = createStore<TraceState>({
  choice: null,
  signal: null,
  connections: null,
  loading: false,
  error: null,
  focus: "drivers",
  history: [],
});

export function useTrace(): TraceState {
  return useStore(traceStore);
}

const fail = (error: string) => traceStore.set((s) => ({ ...s, loading: false, choice: null, error }));

/** The index as a project-relative file name for the cursor's file. */
export function projectFile(file: string | undefined): string | undefined {
  const root = getProjectRoot();
  return file && root ? relativeTo(root, file) : file;
}

// ---- instance chooser ---------------------------------------------------------------------

let pending: { resolve: (hits: SignalHit[] | null) => void } | null = null;

function settlePending(hits: SignalHit[] | null): void {
  const p = pending;
  pending = null;
  p?.resolve(hits);
}

/**
 * Asks which instance(s) the user means and shows the answer in the Trace panel. Resolves with
 * the chosen hits, or null when the user dismissed it (or another question replaced it).
 */
export function pickInstances(purpose: ChoicePurpose, title: string, hits: SignalHit[]): Promise<SignalHit[] | null> {
  settlePending(null);
  return new Promise((resolve) => {
    pending = { resolve };
    traceStore.set((s) => ({ ...s, choice: { purpose, title, hits }, error: null }));
    showBottomPanel(PANEL_ID);
  });
}

/** The panel's answer to the chooser. `null` dismisses it. */
export function answerChoice(chosen: SignalHit[] | null): void {
  const c = traceStore.get().choice;
  traceStore.set((s) => ({ ...s, choice: null }));
  if (!c) return;
  if (pending) {
    settlePending(chosen);
  }
}

// ---- tracing ------------------------------------------------------------------------------

/** Loads the drivers and loads of the signal at `path` into the panel. */
export async function showSignal(path: string, focus: Focus, opts: { push?: boolean } = {}): Promise<boolean> {
  const root = getProjectRoot();
  if (!root) {
    fail("Open a project first.");
    return false;
  }
  showBottomPanel(PANEL_ID);
  const prev = traceStore.get().signal?.path;
  traceStore.set((s) => ({ ...s, loading: true, error: null, focus }));
  try {
    const c = await crossprobeBridge.connections({ root, path });
    if (!c) {
      fail(`${path} is not a signal of the elaborated design.`);
      return false;
    }
    traceStore.set((s) => ({
      ...s,
      loading: false,
      signal: c.signal,
      connections: c,
      error: null,
      history: opts.push !== false && prev && prev !== path ? [...s.history, prev].slice(-30) : s.history,
    }));
    return true;
  } catch (e) {
    fail(e instanceof Error ? e.message : String(e));
    return false;
  }
}

/** Goes back to the previously shown signal. */
export async function traceBack(): Promise<void> {
  const { history, focus } = traceStore.get();
  const prev = history.at(-1);
  if (!prev) return;
  traceStore.set((s) => ({ ...s, history: s.history.slice(0, -1) }));
  await showSignal(prev, focus, { push: false });
}

export interface IdentifierAt {
  name: string;
  /** Absolute path of the editor's file. */
  file?: string;
  line?: number;
}

/** "Show drivers" / "Show loads" for an identifier in the editor. */
export async function traceIdentifier(at: IdentifierAt, focus: Focus): Promise<void> {
  const root = getProjectRoot();
  if (!root) {
    showBottomPanel(PANEL_ID);
    fail("Open a project first.");
    return;
  }
  showBottomPanel(PANEL_ID);
  traceStore.set((s) => ({ ...s, loading: true, error: null, focus }));
  const state = await ensureIndex();
  if (!state.status?.available) {
    fail(state.message ?? "The design has not been elaborated yet.");
    return;
  }
  try {
    const file = projectFile(at.file);
    const found = await crossprobeBridge.find({ root, name: at.name, ...(file ? { file } : {}), ...(at.line ? { line: at.line } : {}) });
    if (found.hits.length === 0) {
      fail(`"${at.name}" is not a signal in the elaborated design (is it inside a module that is instantiated from the top?).`);
      return;
    }
    let hit = found.hits[0]!;
    if (found.hits.length > 1) {
      const chosen = await pickInstances("trace", `"${at.name}" is in ${found.hits.length} instances. Which one?`, found.hits);
      if (!chosen || chosen.length === 0) {
        traceStore.set((s) => ({ ...s, loading: false }));
        return;
      }
      hit = chosen[0]!;
    }
    await showSignal(hit.path, focus);
  } catch (e) {
    fail(e instanceof Error ? e.message : String(e));
  }
}

// ---- jumping to source --------------------------------------------------------------------

export function openAt(at: SrcRef): Promise<void> {
  return openFile(at.file, { line: at.line, column: at.column });
}

export function openLink(link: Link): Promise<void> {
  return openAt(link.at);
}

/** Waveform -> editor: open where the signal at a waveform path is declared. */
export async function gotoDeclaration(path: string): Promise<{ ok: boolean; message: string }> {
  const root = getProjectRoot();
  if (!root) return { ok: false, message: "Open a project first." };
  const state = await ensureIndex();
  if (!state.status?.available) return { ok: false, message: state.message ?? "The design has not been elaborated yet." };
  let hits: SignalHit[];
  try {
    hits = await crossprobeBridge.resolvePath({ root, path });
  } catch (e) {
    return { ok: false, message: e instanceof Error ? e.message : String(e) };
  }
  if (hits.length === 0) return { ok: false, message: `${path} is not in the elaborated design.` };
  let hit = hits[0]!;
  if (hits.length > 1) {
    const chosen = await pickInstances("declaration", `${path} could be any of these. Open which declaration?`, hits);
    if (!chosen || chosen.length === 0) return { ok: false, message: "Cancelled." };
    hit = chosen[0]!;
  }
  await openAt(hit.decl);
  return { ok: true, message: `${hit.path} is declared at ${hit.decl.file}:${hit.decl.line}` };
}
