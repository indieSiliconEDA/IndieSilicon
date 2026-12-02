// The outline (document symbols of the active file) for the side bar. State and fetching live
// here; `OutlineView.tsx` only draws it.

import { createStore } from "../../../core/store.ts";
import { tabsStore } from "../../../core/tabs.ts";
import { pathKey } from "../../../core/paths.ts";
import { getClient, onClient } from "./session.ts";
import { pathToUri, toOutline } from "./protocol.ts";
import type { OutlineItem } from "./protocol.ts";

export interface OutlineState {
  /** Absolute path of the file the symbols belong to; null when no Verilog file is active. */
  path: string | null;
  items: OutlineItem[];
  loading: boolean;
  /** Why there are no symbols, when the server is the reason. */
  note: string | null;
}

export const outlineStore = createStore<OutlineState>({ path: null, items: [], loading: false, note: null });

const DEBOUNCE_MS = 400;
const HDL = /\.(v|vh|sv|svh)$/i;

/** The absolute path of the active tab when it is a Verilog/SystemVerilog file. */
export function activeHdlPath(): string | null {
  const { activeId, tabs } = tabsStore.get();
  const tab = tabs.find((t) => t.id === activeId);
  const path = tab?.kind === "file" ? String(tab.params?.["path"] ?? "") : "";
  return HDL.test(path) ? path : null;
}

let timer: ReturnType<typeof setTimeout> | null = null;
let seq = 0;

/** Re-reads the symbols of the active file now. */
export async function refreshOutline(): Promise<void> {
  const mine = ++seq;
  const path = activeHdlPath();
  const client = getClient();
  if (!path) {
    outlineStore.set({ path: null, items: [], loading: false, note: null });
    return;
  }
  if (!client) {
    outlineStore.set((s) => ({ path, items: s.path === path ? s.items : [], loading: false, note: "The language server is not running." }));
    return;
  }
  outlineStore.set((s) => ({ path, items: s.path === path ? s.items : [], loading: true, note: null }));
  try {
    const symbols = await client.documentSymbols(pathToUri(path));
    if (mine !== seq) return;
    outlineStore.set({ path, items: toOutline(symbols), loading: false, note: null });
  } catch (e) {
    if (mine !== seq) return;
    outlineStore.set({ path, items: [], loading: false, note: e instanceof Error ? e.message : String(e) });
  }
}

function schedule(): void {
  if (timer) clearTimeout(timer);
  timer = setTimeout(() => {
    timer = null;
    void refreshOutline();
  }, DEBOUNCE_MS);
}

/** Called by the editor binding when a document changed. */
export function noteDocumentChanged(key: string): void {
  const path = activeHdlPath();
  if (path && pathKey(path) === key) schedule();
}

/** Keeps the outline following the active tab and the server. Returns a cleanup. */
export function startOutline(): () => void {
  let lastActive = tabsStore.get().activeId;
  const offTabs = tabsStore.subscribe(() => {
    const id = tabsStore.get().activeId;
    if (id === lastActive) return;
    lastActive = id;
    void refreshOutline();
  });
  const offClient = onClient(() => void refreshOutline());
  void refreshOutline();
  return () => {
    offTabs();
    offClient();
    if (timer) clearTimeout(timer);
    timer = null;
    seq++;
  };
}
