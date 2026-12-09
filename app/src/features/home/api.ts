// State of the Home page. Everything shown comes from the core (`project_summary`, the recent list);
// nothing is computed here (hard rule 3). A failed call reads as "nothing known": empty list, no summary.

import { invoke } from "@tauri-apps/api/core";

import { createStore, useStore } from "../../core/store.ts";
import { activateTab, openTab } from "../../core/tabs.ts";
import { api } from "../../ipc/index.ts";
import type { ProjectSummary, RecentProject } from "../../ipc/index.ts";
import { flowStore } from "../flow/api.ts";
import { getProjectRoot, openProjectDir, projectStore } from "../project/api.ts";
import { onRunFinished } from "../runs/api.ts";
import { onTestsFinished } from "../tests/api.ts";

export const HOME_TAB = { id: "home", kind: "home", title: "Home" } as const;

export const recentStore = createStore<RecentProject[]>([]);
export const summaryStore = createStore<ProjectSummary | null>(null);

export const useRecent = (): RecentProject[] => useStore(recentStore);
export const useSummary = (): ProjectSummary | null => useStore(summaryStore);

export function openHome(): void {
  openTab({ ...HOME_TAB });
  activateTab(HOME_TAB.id);
}

export async function refreshRecent(): Promise<void> {
  try {
    recentStore.set(await api.recentProjects());
  } catch {
    recentStore.set([]);
  }
}

let latest = 0;

export async function refreshSummary(): Promise<void> {
  const root = getProjectRoot();
  const mine = ++latest;
  let next: ProjectSummary | null = null;
  if (root) {
    try {
      next = await api.projectSummary(root);
    } catch {
      /* keep null: the card shows dashes */
    }
  }
  if (mine === latest) summaryStore.set(next);
}

export async function removeRecent(path: string): Promise<void> {
  try {
    await api.recentRemove(path);
  } finally {
    await refreshRecent();
  }
}

export const openRecent = (path: string): Promise<boolean> => openProjectDir(path);

/** Share to community (ADR-022): the browser opens a prefilled GitHub Discussions post; nothing is sent. */
export async function shareToCommunity(): Promise<void> {
  const root = getProjectRoot();
  if (!root) return;
  try {
    await invoke("community_share", { root });
  } catch (e) {
    throw new Error(e instanceof Error ? e.message : String(e));
  }
}

/** Opens the Home tab on launch and keeps the summary and the recent list current. */
export function startHome(): () => void {
  openHome();
  void refreshRecent();
  let root = getProjectRoot();
  void refreshSummary();
  const offProject = projectStore.subscribe(() => {
    const next = getProjectRoot();
    if (next === root) return;
    root = next;
    void refreshSummary();
    if (next) void api.recentAdd(next).catch(() => undefined).then(refreshRecent);
  });
  const offRuns = onRunFinished(() => void refreshSummary());
  const offTests = onTestsFinished(() => void refreshSummary());
  let flowRunning = flowStore.get().run !== null;
  const offFlow = flowStore.subscribe(() => {
    const running = flowStore.get().run !== null;
    if (flowRunning && !running) void refreshSummary();
    flowRunning = running;
  });
  return () => {
    offProject();
    offRuns();
    offTests();
    offFlow();
  };
}
