// Stage state for the stage bar. The state comes from the core (`project_status`); nothing here
// computes it (hard rule 3). When the command is missing or fails, every stage reads "not run".

import { invoke } from "@tauri-apps/api/core";

import { STAGES } from "../../core/stages.ts";
import { createStore, useStore } from "../../core/store.ts";
import { inTauri } from "../../ipc/index.ts";
import { flowStore } from "../flow/api.ts";
import { getProjectRoot, projectStore } from "../project/api.ts";
import { onRunFinished } from "../runs/api.ts";
import { onTestsFinished } from "../tests/api.ts";
import type { ProjectStatus, StageState, StageStatus } from "./types.ts";

export const EMPTY_STATUS: ProjectStatus = {
  stages: STAGES.map((s) => ({ stage: s.id, state: "not_run", summary: "", checks: [] })),
  pdk_class: null,
  learning_note: null,
};

export const statusStore = createStore<ProjectStatus>(EMPTY_STATUS);

export function useProjectStatus(): ProjectStatus {
  return useStore(statusStore);
}

const STATES: StageState[] = ["not_run", "ok", "warn", "fail"];

/** Accepts the engine's JSON; anything that does not fit reads as "not run" for that stage. */
export function parseProjectStatus(raw: unknown): ProjectStatus {
  const o = (raw && typeof raw === "object" ? raw : {}) as Record<string, unknown>;
  const list = Array.isArray(o["stages"]) ? (o["stages"] as Record<string, unknown>[]) : [];
  const stages: StageStatus[] = STAGES.map((s) => {
    const f = list.find((x) => x?.["stage"] === s.id);
    const state = STATES.find((v) => v === f?.["state"]) ?? "not_run";
    return {
      stage: s.id,
      state,
      summary: typeof f?.["summary"] === "string" ? f["summary"] : "",
      checks: Array.isArray(f?.["checks"]) ? (f["checks"] as StageStatus["checks"]) : [],
    };
  });
  const pdk = o["pdk_class"];
  const note = o["learning_note"];
  return { stages, pdk_class: pdk === "fab" || pdk === "learning" ? pdk : null, learning_note: typeof note === "string" ? note : null };
}

// shortcut: a direct invoke here (ipc/bridge.ts is the one module that talks to Tauri); move it
// into IndieApi when U1a's `projectStatus` lands and the two type copies are unified.
let fetcher: (root: string) => Promise<unknown> = (root) => (inTauri() ? invoke("project_status", { root }) : Promise.reject(new Error("no backend")));

/** Test hook: replaces the call to the core. Returns the previous fetcher. */
export function setStatusFetcher(f: (root: string) => Promise<unknown>): (root: string) => Promise<unknown> {
  const prev = fetcher;
  fetcher = f;
  return prev;
}

let latest = 0;

/** Asks the core for the status of the open project. Falls back to "not run" on any failure. */
export async function refreshProjectStatus(): Promise<void> {
  const root = getProjectRoot();
  const mine = ++latest;
  let next = EMPTY_STATUS;
  if (root) {
    try {
      next = parseProjectStatus(await fetcher(root));
    } catch {
      /* command missing (older core) or failed: keep "not run" */
    }
  }
  if (mine === latest) statusStore.set(next);
}

/** Keeps the store current: when the project changes and when a lint/sim/synth, test or flow run finishes. */
export function startProjectStatus(): () => void {
  let root = getProjectRoot();
  const offProject = projectStore.subscribe(() => {
    const next = getProjectRoot();
    if (next === root) return;
    root = next;
    void refreshProjectStatus();
  });
  const offRuns = onRunFinished(() => void refreshProjectStatus());
  const offTests = onTestsFinished(() => void refreshProjectStatus());
  let flowRunning = flowStore.get().run !== null;
  const offFlow = flowStore.subscribe(() => {
    const running = flowStore.get().run !== null;
    if (flowRunning && !running) void refreshProjectStatus();
    flowRunning = running;
  });
  void refreshProjectStatus();
  return () => {
    offProject();
    offRuns();
    offTests();
    offFlow();
  };
}
