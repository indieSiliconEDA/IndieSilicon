// Shell layout state (which side bars and bottom panel are open, and their sizes).
// Persisted per viewer in localStorage, one layout per stage (`indie.layout.v2`). `layoutStore`
// always holds the layout of the CURRENT stage, so features keep driving it as before (for
// example to reveal their bottom panel when a run starts); `setStage` swaps it.

import { contributions } from "./registry.ts";
import { STAGES } from "./stages.ts";
import type { Stage } from "./stages.ts";
import { createStore, safeStorage, useStore } from "./store.ts";

export interface LayoutState {
  /** Id of the open activity of the left side bar, or null when collapsed. */
  leftActivity: string | null;
  rightActivity: string | null;
  /** Id of the active bottom panel. */
  bottomPanel: string | null;
  bottomOpen: boolean;
  leftWidth: number;
  rightWidth: number;
  bottomHeight: number;
  /** Height of the details section (file, cell, check...) at the bottom of the left column. */
  inspectorHeight: number;
}

export type StageLayouts = Record<Stage, LayoutState>;

const KEY_V1 = "indie.layout.v1";
const KEY = "indie.layout.v2";

export const LIMITS = {
  side: { min: 160, max: 640 },
  bottom: { min: 80, max: 700 },
  inspector: { min: 80, max: 700 },
};

/** Dock tabs renamed by U4 (Output is Logs, Problems is Messages). Saved layouts, presets and callers may still use the old ids. */
const PANEL_ALIASES: Record<string, string> = { output: "logs", problems: "messages" };

export function panelId<T extends string | null>(id: T): T {
  return ((id !== null && PANEL_ALIASES[id]) || id) as T;
}

const DEFAULTS: LayoutState = {
  leftActivity: "project",
  rightActivity: null,
  bottomPanel: "logs",
  bottomOpen: true,
  leftWidth: 260,
  rightWidth: 340,
  bottomHeight: 240,
  inspectorHeight: 260,
};

/** The side bar a stage opens first (null: no activity of that stage has a side bar view). */
const LEFT_DEFAULT: Record<Stage, string | null> = { design: "project", verify: "tests", synthesize: null, implement: "flow", analyze: null };

export function defaultLayout(stage: Stage): LayoutState {
  return { ...DEFAULTS, leftActivity: LEFT_DEFAULT[stage] };
}

function parse(raw: string | null): Record<string, unknown> | null {
  if (!raw) return null;
  try {
    const v: unknown = JSON.parse(raw);
    return v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
  } catch {
    return null;
  }
}

/**
 * What to start with, from the raw stored strings. A v2 value wins. Otherwise a v1 layout (one
 * layout for the whole window) becomes the Design layout and the other stages start from defaults.
 */
export function loadLayouts(v1: string | null, v2: string | null): { stage: Stage; layouts: StageLayouts } {
  const saved = parse(v2);
  const old = parse(v1);
  const stored = (saved?.["layouts"] ?? {}) as Record<string, Partial<LayoutState> | undefined>;
  const layouts = {} as StageLayouts;
  for (const { id } of STAGES) {
    const fromV1 = id === "design" && !saved ? (old as Partial<LayoutState> | null) : null;
    const merged = { ...defaultLayout(id), ...(stored[id] ?? fromV1 ?? {}) };
    layouts[id] = { ...merged, bottomPanel: panelId(merged.bottomPanel) };
  }
  const stage = STAGES.find((s) => s.id === saved?.["stage"])?.id ?? "design";
  return { stage, layouts };
}

const initial = loadLayouts(safeStorage.get(KEY_V1), safeStorage.get(KEY));
/** The layout of the current stage. */
export const layoutStore = createStore<LayoutState>(initial.layouts[initial.stage]);
export const stageStore = createStore<Stage>(initial.stage);
// Layouts of the stages that are not current (the current one lives in `layoutStore`).
const parked: StageLayouts = initial.layouts;
let switching = false;

function persist(): void {
  if (switching) return;
  safeStorage.set(KEY, JSON.stringify({ stage: stageStore.get(), layouts: { ...parked, [stageStore.get()]: layoutStore.get() } }));
}
layoutStore.subscribe(persist);

/**
 * A stage workspace preset (docs/ui-roadmap.md U3): which side bar, widths and dock a stage opens with. It is a
 * default, never an override: it applies only while the stage still has exactly its built-in layout, so a layout
 * the user changed (and saved) wins, and a second call (hot reload, a later session) changes nothing.
 */
export function registerStagePreset(stage: Stage, preset: Partial<LayoutState>): void {
  const isCurrent = stage === stageStore.get();
  const current = isCurrent ? layoutStore.get() : parked[stage];
  const base = defaultLayout(stage);
  if ((Object.keys(base) as (keyof LayoutState)[]).some((k) => current[k] !== base[k])) return;
  const next = { ...current, ...preset, bottomPanel: panelId(preset.bottomPanel ?? current.bottomPanel) };
  if (isCurrent) layoutStore.set(next);
  else {
    parked[stage] = next;
    persist();
  }
}

export function currentStage(): Stage {
  return stageStore.get();
}

export function useStage(): Stage {
  return useStore(stageStore);
}

/** Switches the stage and restores the layout that stage had. The right panel (AI assistant) stays as it
 * is: a stage never opens it on its own. */
export function setStage(next: Stage): void {
  const from = stageStore.get();
  if (next === from) return;
  const current = layoutStore.get();
  parked[from] = current;
  switching = true;
  stageStore.set(next);
  layoutStore.set({ ...parked[next], rightActivity: current.rightActivity });
  switching = false;
  persist();
}

export function clamp(n: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, n));
}

/** Opens `id` in its side bar. The right bar (the assistant) collapses when `id` is already open; the left one never does: one view always stays selected. */
export function toggleActivity(side: "left" | "right", id: string): void {
  const key = side === "left" ? "leftActivity" : "rightActivity";
  layoutStore.set((s) => ({ ...s, [key]: side === "right" && s[key] === id ? null : id }));
}

export function showActivity(side: "left" | "right", id: string): void {
  // A left activity the current stage does not show (Tests on Analyze): go to the first stage that does.
  const stages = side === "left" ? contributions.activities().find((a) => a.id === id)?.stages : undefined;
  if (stages && !stages.includes(stageStore.get())) setStage(stages[0]!);
  const key = side === "left" ? "leftActivity" : "rightActivity";
  layoutStore.set((s) => ({ ...s, [key]: id }));
}

/** Makes `id` the visible bottom panel and opens the bottom area. */
export function showBottomPanel(id: string): void {
  layoutStore.set((s) => ({ ...s, bottomPanel: panelId(id), bottomOpen: true }));
}

export function toggleBottom(): void {
  layoutStore.set((s) => ({ ...s, bottomOpen: !s.bottomOpen }));
}

/** Collapses the left side bar, or reopens the first activity of the stage that has a view. */
export function toggleLeft(fallback: string | null): void {
  layoutStore.set((s) => ({ ...s, leftActivity: s.leftActivity ? null : fallback }));
}

/** What "Maximise viewer" hid, so that toggling it again (or closing the viewer) puts it back. Not persisted. */
export const maximisedStore = createStore<Pick<LayoutState, "bottomOpen" | "rightActivity"> | null>(null);

/** Hides the dock and the right inspector, or restores them. */
export function toggleMaximised(): void {
  const saved = maximisedStore.get();
  maximisedStore.set(saved ? null : { bottomOpen: layoutStore.get().bottomOpen, rightActivity: layoutStore.get().rightActivity });
  layoutStore.set((s) => (saved ? { ...s, ...saved } : { ...s, bottomOpen: false, rightActivity: null }));
}

export function setSize(key: "leftWidth" | "rightWidth" | "bottomHeight" | "inspectorHeight", value: number): void {
  const lim = key === "bottomHeight" ? LIMITS.bottom : key === "inspectorHeight" ? LIMITS.inspector : LIMITS.side;
  layoutStore.set((s) => ({ ...s, [key]: clamp(Math.round(value), lim.min, lim.max) }));
}
