// The tabs of the editor area. Any feature can open a tab; the `TabView` registered for the
// tab's `kind` renders it. Text files are kind `file` (features/editor).

import type { TabDescriptor } from "./registry.ts";
import { createStore } from "./store.ts";

export interface TabsState {
  tabs: TabDescriptor[];
  activeId: string | null;
  /** Ids of tabs with unsaved changes. */
  dirty: Record<string, true>;
}

export const tabsStore = createStore<TabsState>({ tabs: [], activeId: null, dirty: {} });

type ClosedListener = (tab: TabDescriptor) => void;
const closedListeners = new Set<ClosedListener>();

/** Called after a tab is closed (dispose models, subscriptions). Returns an unsubscribe. */
export function onTabClosed(cb: ClosedListener): () => void {
  closedListeners.add(cb);
  return () => closedListeners.delete(cb);
}

/** Opens the tab, or activates it when its id is already open (updating its title). */
export function openTab(tab: TabDescriptor): void {
  tabsStore.set((s) => {
    const exists = s.tabs.some((t) => t.id === tab.id);
    return {
      ...s,
      tabs: exists ? s.tabs.map((t) => (t.id === tab.id ? tab : t)) : [...s.tabs, tab],
      activeId: tab.id,
    };
  });
}

export function activateTab(id: string): void {
  if (tabsStore.get().tabs.some((t) => t.id === id)) tabsStore.set((s) => ({ ...s, activeId: id }));
}

export function closeTab(id: string): void {
  const before = tabsStore.get();
  const index = before.tabs.findIndex((t) => t.id === id);
  if (index < 0) return;
  const closed = before.tabs[index]!;
  const tabs = before.tabs.filter((t) => t.id !== id);
  let activeId = before.activeId;
  if (activeId === id) activeId = (tabs[index] ?? tabs[index - 1] ?? null)?.id ?? null;
  const dirty = { ...before.dirty };
  delete dirty[id];
  tabsStore.set({ tabs, activeId, dirty });
  for (const l of [...closedListeners]) l(closed);
}

/** Moves a tab to position `to` (dragging a tab onto another, or Ctrl+Shift+PageUp/PageDown). */
export function moveTab(id: string, to: number): void {
  tabsStore.set((s) => {
    const from = s.tabs.findIndex((t) => t.id === id);
    if (from < 0 || to < 0 || to >= s.tabs.length || from === to) return s;
    const tabs = [...s.tabs];
    tabs.splice(to, 0, ...tabs.splice(from, 1));
    return { ...s, tabs };
  });
}

export function setTabDirty(id: string, dirty: boolean): void {
  const current = !!tabsStore.get().dirty[id];
  if (current === dirty) return;
  tabsStore.set((s) => {
    const next = { ...s.dirty };
    if (dirty) next[id] = true;
    else delete next[id];
    return { ...s, dirty: next };
  });
}

export function isTabOpen(id: string): boolean {
  return tabsStore.get().tabs.some((t) => t.id === id);
}
