// Public API of the layout feature: one KLayout per project, driven from the app.
//
//   layoutStore / useLayout(select)       what the Layout tab shows
//   showDrcInLayout(runDir, rule, box)    signoff "Show in layout" for a DRC marker
//   showPathInLayout(runDir, pins)        signoff "Show path in layout" for a timing path
//   openRun(runDir) / closeLayout() / cancelLayout()
//   startPolling()                        selection events from KLayout (best effort)
//   runThumbnail(runDir)                  blob URL of a run's layout picture

import { createStore, useStore } from "../../core/store.ts";
import { openTab } from "../../core/tabs.ts";
import { openFile } from "../editor/api.ts";
import { flowStore } from "../flow/api.ts";
import type { RunEntry } from "../flow/types.ts";
import { getProjectRoot } from "../project/api.ts";
import { layoutBridge } from "./bridge.ts";
import type { Picked, Rect } from "./types.ts";

export const LAYOUT_TAB_ID = "layout";

export interface LayoutState {
  open: boolean;
  busy: boolean;
  runDir: string | null;
  /** Why KLayout shows default colours, when it does. */
  lypNote: string | null;
  /** One line about the last thing shown in KLayout. */
  last: string | null;
  error: string | null;
  /** The newest selection made in KLayout (null: none, or cleared). */
  selection: Picked | null;
}

const initial = (): LayoutState => ({ open: false, busy: false, runDir: null, lypNote: null, last: null, error: null, selection: null });

export const layoutStore = createStore<LayoutState>(initial());

export function useLayout<S>(select: (s: LayoutState) => S): S {
  return useStore(layoutStore, select);
}

export function resetLayoutState(): void {
  layoutStore.set(initial());
}

export function openLayoutTab(): void {
  openTab({ id: LAYOUT_TAB_ID, kind: "layout", title: "Layout" });
}

const patch = (p: Partial<LayoutState>): void => layoutStore.set((s) => ({ ...s, ...p }));

const fmtBox = (b: Rect): string => b.map((n) => Math.round(n * 1000) / 1000).join(", ");

/** Runs one KLayout action: busy flag, error to the Layout tab (so the failure is not silent). */
async function act(work: (root: string) => Promise<Partial<LayoutState>>): Promise<void> {
  const root = getProjectRoot();
  if (!root) {
    patch({ error: "Open a project first." });
    openLayoutTab();
    return;
  }
  patch({ busy: true, error: null });
  try {
    patch({ busy: false, open: true, ...(await work(root)) });
  } catch (e) {
    patch({ busy: false, error: e instanceof Error ? e.message : String(e) });
    openLayoutTab();
  }
}

/** Shows a flow run in KLayout (null = the latest run). */
export function openRun(runDir: string | null): Promise<void> {
  return act(async (root) => {
    const o = await layoutBridge.open(root, runDir);
    return { runDir: o.run_dir, lypNote: o.lyp_note, last: `${o.reused ? "Switched to" : "Opened"} ${o.top_cell}` };
  });
}

export function showDrcInLayout(runDir: string | null, rule: string, box: Rect): Promise<void> {
  return act(async (root) => {
    const r = await layoutBridge.showDrc(root, runDir, rule, box);
    const how = r.by === "marker" ? "marker" : "box";
    return { runDir, last: `DRC ${rule}: ${how} at ${fmtBox(r.area)} um${r.note ? ` (${r.note})` : ""}` };
  });
}

export function showPathInLayout(runDir: string | null, pins: string[]): Promise<void> {
  return act(async (root) => {
    const r = await layoutBridge.showPath(root, runDir, pins);
    const skipped = r.missing.length > 0 ? `, ${r.missing.length} pins are ports or unknown` : "";
    return { runDir, last: `Timing path: ${r.boxes.length} cells highlighted${skipped}` };
  });
}

export async function closeLayout(): Promise<void> {
  try {
    await layoutBridge.close();
  } finally {
    patch({ open: false, selection: null, last: null });
  }
}

export async function cancelLayout(): Promise<void> {
  await layoutBridge.cancel();
}

/** One round of the event poll. Returns whether KLayout is still there. */
export async function pollOnce(): Promise<boolean> {
  const p = await layoutBridge.events();
  const newest = p.selections.at(-1);
  if (p.closed) patch({ open: false, selection: null, last: "KLayout was closed" });
  else if (newest) patch({ selection: newest.count > 0 ? newest : null });
  return !p.closed;
}

/** Polls while a session is open. Returns the stop function. */
export function startPolling(everyMs = 700): () => void {
  let busy = false;
  const id = setInterval(() => {
    if (busy || !layoutStore.get().open) return;
    busy = true;
    pollOnce()
      .catch(() => undefined)
      .finally(() => (busy = false));
  }, everyMs);
  return () => clearInterval(id);
}

/** `/work/rtl/spm.v:61.14-61.19` -> project-relative path and position. */
export function parseSource(src: string): { path: string; line: number; column: number } | null {
  const m = /^(.*?):(\d+)(?:\.(\d+))?/.exec(src);
  if (!m) return null;
  return { path: m[1]!.replace(/^\/work\//, ""), line: Number(m[2]), column: Number(m[3] ?? 1) };
}

export async function openSelectionSource(p: Picked): Promise<void> {
  const root = getProjectRoot();
  const at = p.source ? parseSource(p.source) : null;
  if (root && at) await openFile(`${root.replace(/[\\/]$/, "")}/${at.path}`, { line: at.line, column: at.column });
}

const thumbs = new Map<string, Promise<string>>();

/** A blob URL of the run's layout picture (LibreLane's own render, else a batch render). Cached. */
export function runThumbnail(runDir: string): Promise<string> {
  const root = getProjectRoot();
  if (!root) return Promise.reject(new Error("Open a project first."));
  const key = `${root}\n${runDir}`;
  let p = thumbs.get(key);
  if (!p) {
    p = layoutBridge.thumbnail(root, runDir).then((png) => URL.createObjectURL(new Blob([png as BlobPart], { type: "image/png" })));
    p.catch(() => thumbs.delete(key));
    thumbs.set(key, p);
  }
  return p;
}

export function clearThumbnails(): void {
  for (const p of [...thumbs.values(), ...views.values()]) void p.then((u) => URL.revokeObjectURL(u), () => undefined);
  thumbs.clear();
  views.clear();
}

// ---- the in-app layout viewer (a tab that pans and zooms a large render of a run) -------------

export const LAYOUT_VIEW_TAB_ID = "layout-view";
export const LAYOUT_VIEW_KIND = "layout-view";

/** The run the viewer tab shows. */
export const viewerStore = createStore<{ runDir: string | null }>({ runDir: null });

/** The newest flow run that finished (runs come newest first), whose GDS the viewer shows. */
export function latestFinishedRun(history: RunEntry[]): RunEntry | null {
  return history.find((r) => r.op === "flow" && r.status === "ok") ?? null;
}

/** Opens the viewer tab on `runDir` (default: the newest finished run). */
export function openLayoutViewer(runDir?: string): void {
  const dir = runDir ?? latestFinishedRun(flowStore.get().history)?.dir ?? null;
  viewerStore.set({ runDir: dir });
  openTab({ id: LAYOUT_VIEW_TAB_ID, kind: LAYOUT_VIEW_KIND, title: "Layout view" });
}

const views = new Map<string, Promise<string>>();

/** A blob URL of the run's large render (made by KLayout once per run, then read from disk). Cached. */
export function runView(runDir: string): Promise<string> {
  const root = getProjectRoot();
  if (!root) return Promise.reject(new Error("Open a project first."));
  const key = `${root}\n${runDir}`;
  let p = views.get(key);
  if (!p) {
    p = layoutBridge.view(root, runDir).then((png) => URL.createObjectURL(new Blob([png as BlobPart], { type: "image/png" })));
    p.catch(() => views.delete(key));
    views.set(key, p);
  }
  return p;
}
