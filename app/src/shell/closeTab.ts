import { closeTab, tabsStore } from "../core/tabs.ts";

/** Closes a tab, asking first when it has unsaved changes. */
export function requestCloseTab(id: string): void {
  const { tabs, dirty } = tabsStore.get();
  const tab = tabs.find((t) => t.id === id);
  if (!tab) return;
  if (dirty[id] && !window.confirm(`${tab.title} has unsaved changes. Close it and discard them?`)) return;
  closeTab(id);
}
