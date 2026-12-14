// The feature registry. Every area of the app (project tree, editor, runs, problems,
// doctor, and everything Wave 2 adds) is a "feature" that contributes UI to named slots.
// The shell renders the slots; it never imports a feature. See docs/status/2A-app-shell.md.

import type { ComponentType, ReactNode } from "react";

import type { Stage } from "./stages.ts";
import { createStore, useStore } from "./store.ts";

/** Identifies something shown in a tab of the editor area. */
export interface TabDescriptor {
  /** Unique across all tabs, e.g. `file:c:/proj/rtl/a.v`. */
  id: string;
  /** Selects the `TabView` that renders it. */
  kind: string;
  title: string;
  /** Free-form data for the view (a path, a run id, ...). */
  params?: Record<string, unknown>;
}

/** An activity bar button. With `view` it opens a side bar; with `run` it is a plain button. */
export interface ActivityContribution {
  id: string;
  label: string;
  icon: ReactNode;
  /** Ascending. Default 100. */
  order?: number;
  /** `left` (default) is the main side bar; `right` is the secondary side bar (AI panel). */
  side?: "left" | "right";
  /** `bottom` puts the button at the lower end of the bar (settings, doctor). */
  position?: "top" | "bottom";
  view?: ComponentType;
  run?: () => void;
  /** With `run`: the id of the tab `run` opens. The button is lit while that tab is the one in front. */
  tab?: string;
  /** Stages whose left rail shows it. Absent: every stage. Right-side activities show in all stages. */
  stages?: Stage[];
}

export interface BottomPanelContribution {
  id: string;
  label: string;
  order?: number;
  component: ComponentType;
  /** Rendered next to the tab label (for example a problem count). It may use hooks. */
  Badge?: ComponentType;
  /** Stages whose dock shows it. Absent: every stage. */
  stages?: Stage[];
}

/** What `ToolbarAction.useStatus` returns. */
export interface ActionStatus {
  enabled: boolean;
  /** Shows the button as running. */
  active?: boolean;
  /** Hides the button (for example Cancel while nothing runs). */
  hidden?: boolean;
}

export interface ToolbarAction {
  id: string;
  label: string;
  title?: string;
  icon?: ReactNode;
  order?: number;
  /** Stages whose action strip shows it. Absent: every stage. */
  stages?: Stage[];
  /** Buttons with the same group sit together, with a separator between groups. */
  group?: string;
  /** A React hook, called on every render of the toolbar. */
  useStatus?: () => ActionStatus;
  /** The main action of the strip, drawn as the primary (filled) button. */
  primary?: boolean;
  /** Drawn in place of the button (for example a dropdown); it may use hooks. */
  control?: ComponentType;
  run: () => void | Promise<void>;
}

/** Content of the right-hand inspector slot (no feature fills it yet; U3 does). */
export interface InspectorContribution {
  id: string;
  label: string;
  order?: number;
  stages?: Stage[];
  component: ComponentType;
}

export interface StatusItemContribution {
  id: string;
  side: "left" | "right";
  order?: number;
  component: ComponentType;
}

/** Renders the tab content of one `kind`. */
export interface TabView {
  kind: string;
  component: ComponentType<{ tab: TabDescriptor }>;
  /** Keep the view mounted (hidden) while another tab is active, e.g. a waveform viewer. */
  keepAlive?: boolean;
}

export interface CommandContribution {
  id: string;
  title: string;
  run: () => void | Promise<void>;
}

export interface Feature {
  /** Unique, e.g. `terminal`. Matches the folder name under `features/`. */
  id: string;
  activities?: ActivityContribution[];
  bottomPanels?: BottomPanelContribution[];
  toolbar?: ToolbarAction[];
  statusItems?: StatusItemContribution[];
  inspectors?: InspectorContribution[];
  tabViews?: TabView[];
  commands?: CommandContribution[];
  /** Runs once after registration (subscribe to events, restore state). May return a cleanup. */
  init?: () => void | (() => void);
}

const registry = createStore<{ features: Feature[] }>({ features: [] });
const cleanups = new Map<string, () => void>();

/** The id of every contribution in a feature, namespaced by slot, for clash checks. */
function slotIds(f: Feature): string[] {
  return [
    ...(f.activities ?? []).map((x) => `activity '${x.id}'`),
    ...(f.bottomPanels ?? []).map((x) => `bottom panel '${x.id}'`),
    ...(f.toolbar ?? []).map((x) => `toolbar action '${x.id}'`),
    ...(f.statusItems ?? []).map((x) => `status item '${x.id}'`),
    ...(f.inspectors ?? []).map((x) => `inspector '${x.id}'`),
    ...(f.tabViews ?? []).map((x) => `tab view '${x.kind}'`),
    ...(f.commands ?? []).map((x) => `command '${x.id}'`),
  ];
}

/**
 * Adds a feature. Registering the same feature id again replaces it (hot reload). Throws
 * when two contributions of one slot share an id, inside or across features.
 */
export function registerFeature(feature: Feature): void {
  const mine = slotIds(feature);
  const dupInside = mine.find((id, i) => mine.indexOf(id) !== i);
  if (dupInside) throw new Error(`feature '${feature.id}': duplicate ${dupInside}`);

  const others = registry.get().features.filter((f) => f.id !== feature.id);
  for (const other of others) {
    const theirs = new Set(slotIds(other));
    const clash = mine.find((id) => theirs.has(id));
    if (clash) throw new Error(`feature '${feature.id}' and '${other.id}' both contribute ${clash}`);
  }

  cleanups.get(feature.id)?.();
  cleanups.delete(feature.id);
  registry.set({ features: [...others, feature] });
  const cleanup = feature.init?.();
  if (typeof cleanup === "function") cleanups.set(feature.id, cleanup);
}

/** Test helper: removes every feature. */
export function resetRegistry(): void {
  for (const c of cleanups.values()) c();
  cleanups.clear();
  registry.set({ features: [] });
}

const byOrder = <T extends { order?: number }>(a: T, b: T) => (a.order ?? 100) - (b.order ?? 100);

function collect<T>(pick: (f: Feature) => T[] | undefined): T[] {
  return registry.get().features.flatMap((f) => pick(f) ?? []);
}

export const contributions = {
  activities: (): ActivityContribution[] => collect((f) => f.activities).sort(byOrder),
  bottomPanels: (): BottomPanelContribution[] => collect((f) => f.bottomPanels).sort(byOrder),
  toolbar: (): ToolbarAction[] => collect((f) => f.toolbar).sort(byOrder),
  statusItems: (): StatusItemContribution[] => collect((f) => f.statusItems).sort(byOrder),
  inspectors: (): InspectorContribution[] => collect((f) => f.inspectors).sort(byOrder),
  tabViews: (): TabView[] => collect((f) => f.tabViews),
  commands: (): CommandContribution[] => collect((f) => f.commands),
};

type Contributions = typeof contributions;

/** Re-renders when features are registered or removed. */
export function useContributions<K extends keyof Contributions>(kind: K): ReturnType<Contributions[K]> {
  // The selected array identity changes on every registration, which is what we want.
  const features = useStore(registry, (s) => s.features);
  void features;
  return contributions[kind]() as ReturnType<Contributions[K]>;
}

export function runCommand(id: string): void | Promise<void> {
  const cmd = contributions.commands().find((c) => c.id === id);
  if (!cmd) throw new Error(`unknown command '${id}'`);
  return cmd.run();
}
