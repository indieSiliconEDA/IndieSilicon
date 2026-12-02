// Public API of the schematic feature. Other features open the viewer and jump to a source line
// through this file only. It does not import React components or Monaco, so it runs in jsdom tests.
//
//   openSchematic(opts?)          opens the tab (generating the netlist when there is none)
//   generateSchematic()           runs the RTL-level Yosys pass again and reloads the view
//   showInSchematic(path, line)   "Show in schematic": the cells a source line created
//   schematicStore / useSchematic the state (data, current module, selection)
//
// One viewer tab (`schematic`), one netlist per project. Opening a different project clears it.

import { createStore, useStore } from "../../core/store.ts";
import { activateTab, openTab, tabsStore } from "../../core/tabs.ts";
import type { RunRecord } from "../../ipc/index.ts";
import { openFile, saveAll } from "../editor/api.ts";
import { getProjectRoot } from "../project/api.ts";
import { schematicBridge } from "./bridge.ts";
import { defaultModule, fileMatcher, findModule, itemsAtLine, lookupItem, modulePath, placeOf } from "./model.ts";
import type { SchematicData } from "./types.ts";

/** Tab kind and id of the viewer. */
export const SCHEMATIC_TAB_KIND = "schematic";
export const SCHEMATIC_TAB_ID = "schematic";

export type Status = "idle" | "running" | "ready" | "error";

/** What is picked in the drawing: a cell or port (`cell`), or a named net's wires (`net`). */
export interface Selection {
  kind: "cell" | "net";
  name: string;
}

export interface SchematicState {
  status: Status;
  /** Id of the running pass, for cancelling. */
  runId: string | null;
  data: SchematicData | null;
  /** Project root the data belongs to. */
  root: string | null;
  /** The last run's record (for its diagnostics when it failed). */
  record: RunRecord | null;
  error: string | null;
  /** Modules from the top down to the one shown: the breadcrumb. */
  trail: string[];
  /** Modules drawn although they are above the auto-render limit. */
  forced: Record<string, true>;
  selected: Selection | null;
  /** Cells and ports that the editor's cursor line created (best effort). */
  lineItems: string[];
  /** Asks the canvas to centre on something; `nonce` makes a repeat request a new one. */
  focus: { selection: Selection; nonce: number } | null;
  /** A one-line message under the toolbar. */
  notice: string | null;
}

const initial = (): SchematicState => ({
  status: "idle",
  runId: null,
  data: null,
  root: null,
  record: null,
  error: null,
  trail: [],
  forced: {},
  selected: null,
  lineItems: [],
  focus: null,
  notice: null,
});

export const schematicStore = createStore<SchematicState>(initial());

export function useSchematic<S>(select: (s: SchematicState) => S): S {
  return useStore(schematicStore, select);
}

export const currentModuleName = (s: SchematicState): string | null => s.trail[s.trail.length - 1] ?? null;

export function currentModule(s: SchematicState = schematicStore.get()) {
  const name = currentModuleName(s);
  return s.data && name ? findModule(s.data.index, name) : undefined;
}

export function resetSchematic(): void {
  schematicStore.set(initial());
}

let runCounter = 0;
const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** Why a failed pass failed, from its record: the first error diagnostics, else the summary. */
export function failureText(record: RunRecord): string {
  const errors = record.diagnostics.filter((d) => d.severity === "error").map((d) => d.message);
  return errors.length > 0 ? errors.slice(0, 3).join("\n") : record.summary;
}

/**
 * Runs the pass (saving dirty editors first, since Yosys reads the disk) and shows the result. The
 * module being looked at stays when it still exists in the new netlist. Ignored while a pass runs.
 */
export async function generateSchematic(): Promise<void> {
  const root = getProjectRoot();
  if (!root) {
    schematicStore.set((s) => ({ ...s, status: "error", error: "Open a project first." }));
    return;
  }
  if (schematicStore.get().status === "running") return;
  const runId = `schematic-${Date.now().toString(36)}-${++runCounter}`;
  schematicStore.set((s) => ({ ...s, status: "running", runId, error: null, notice: null, root }));
  try {
    await saveAll();
    const { record, data } = await schematicBridge.generate({ root, runId });
    if (!data) {
      const cancelled = record.summary === "cancelled";
      schematicStore.set((s) => ({
        ...s,
        status: cancelled && s.data ? "ready" : "error",
        runId: null,
        record,
        error: cancelled ? "Cancelled." : failureText(record),
        notice: cancelled ? "Cancelled; the earlier schematic is still shown." : null,
      }));
      return;
    }
    schematicStore.set((s) => {
      const top = defaultModule(data.index);
      const keep = s.root === root && s.trail.length > 0 && s.trail.every((m) => findModule(data.index, m));
      return {
        ...s,
        status: "ready",
        runId: null,
        data,
        root,
        record,
        error: null,
        trail: keep ? s.trail : top ? [top] : [],
        forced: keep ? s.forced : {},
        selected: null,
        lineItems: [],
        focus: null,
      };
    });
  } catch (e) {
    schematicStore.set((s) => ({ ...s, status: "error", runId: null, error: message(e) }));
  }
}

/** Kills a running pass. */
export async function cancelSchematic(): Promise<void> {
  const { runId } = schematicStore.get();
  if (!runId) return;
  try {
    await schematicBridge.cancel(runId);
  } catch (e) {
    schematicStore.set((s) => ({ ...s, notice: `Could not cancel: ${message(e)}` }));
  }
}

export interface OpenOptions {
  /** Run the pass again even when a netlist is already loaded. */
  refresh?: boolean;
}

/** Opens the viewer tab. The first time (or with `refresh`) it also generates the netlist. */
export async function openSchematic(opts: OpenOptions = {}): Promise<void> {
  openTab({ id: SCHEMATIC_TAB_ID, kind: SCHEMATIC_TAB_KIND, title: "Schematic" });
  const s = schematicStore.get();
  const otherProject = s.data !== null && s.root !== getProjectRoot();
  if (otherProject) resetSchematic();
  if (opts.refresh || s.data === null || otherProject) await generateSchematic();
}

export const isSchematicOpen = () => tabsStore.get().tabs.some((t) => t.id === SCHEMATIC_TAB_ID);

// ---- navigation and selection -------------------------------------------------------------

/** Shows `name`: a child of the current module is appended to the trail, any other one replaces it. */
export function showModule(name: string): void {
  schematicStore.set((s) => {
    if (!s.data || !findModule(s.data.index, name)) return s;
    const at = s.trail.indexOf(name);
    let trail: string[];
    if (at >= 0) trail = s.trail.slice(0, at + 1);
    else {
      // Keep the breadcrumb a real path: from the module on screen when it instantiates `name`
      // somewhere below, else from the top, else just `name`.
      const here = s.trail[s.trail.length - 1];
      const below = here ? modulePath(s.data.index, here, name) : null;
      const fromTop = s.trail[0] ? modulePath(s.data.index, s.trail[0], name) : null;
      trail = below ? [...s.trail, ...below.slice(1)] : (fromTop ?? [name]);
    }
    return { ...s, trail, selected: null, lineItems: [], focus: null, notice: null };
  });
}

/** Lets a module above the auto-render limit be drawn. */
export function forceRender(module: string): void {
  schematicStore.set((s) => ({ ...s, forced: { ...s.forced, [module]: true } }));
}

let focusNonce = 0;

export function selectItem(selection: Selection | null, opts: { focus?: boolean } = {}): void {
  schematicStore.set((s) => ({
    ...s,
    selected: selection,
    lineItems: [],
    focus: selection && opts.focus ? { selection, nonce: ++focusNonce } : s.focus,
  }));
}

/** Opens the source of a cell, port or net of the current module in the editor. False when it has none. */
export async function openSourceOf(name: string, kind: Selection["kind"] = "cell"): Promise<boolean> {
  const s = schematicStore.get();
  const m = currentModule(s);
  const root = s.root ?? getProjectRoot();
  const ref = m ? (kind === "net" ? m.nets.find((n) => n.name === name) : lookupItem(m, name))?.src[0] : undefined;
  if (!ref || !root) {
    schematicStore.set((st) => ({ ...st, notice: `${name} has no source location (Yosys made it).` }));
    return false;
  }
  const at = placeOf(root, ref);
  await openFile(at.path, { line: at.line, column: at.column });
  return true;
}

// ---- cross-probing from the editor --------------------------------------------------------

/** Cells and ports of `moduleName` that the line `line` of the editor file `path` created. */
export function itemsForLine(moduleName: string, path: string, line: number): string[] {
  const s = schematicStore.get();
  const root = s.root ?? getProjectRoot();
  const m = s.data ? findModule(s.data.index, moduleName) : undefined;
  if (!m || !root) return [];
  return itemsAtLine(m, line, fileMatcher(root, path));
}

/**
 * The editor cursor moved: highlights what its line created in the module on screen. Does nothing
 * (and costs nothing) while no schematic is loaded or the viewer tab is closed.
 */
export function highlightEditorLine(path: string, line: number): void {
  const s = schematicStore.get();
  const name = currentModuleName(s);
  if (!s.data || !name || !isSchematicOpen()) return;
  const items = itemsForLine(name, path, line);
  const same = items.length === s.lineItems.length && items.every((x, i) => x === s.lineItems[i]);
  if (same) return;
  schematicStore.set((st) => ({ ...st, lineItems: items }));
}

/**
 * "Show in schematic": opens the viewer and shows what a source line created. Looks in the module
 * on screen first, then in the others (top first). Returns how many cells and ports it found.
 */
export async function showInSchematic(path: string, line: number): Promise<number> {
  await openSchematic();
  const s = schematicStore.get();
  if (!s.data || s.status === "error") return 0;
  activateTab(SCHEMATIC_TAB_ID);
  const here = currentModuleName(s);
  const order = [...(here ? [here] : []), ...s.data.index.modules.map((m) => m.name).filter((n) => n !== here)];
  for (const module of order) {
    const items = itemsForLine(module, path, line);
    if (items.length === 0) continue;
    if (module !== here) showModule(module);
    schematicStore.set((st) => ({
      ...st,
      selected: null,
      lineItems: items,
      notice: null,
      focus: { selection: { kind: "cell", name: items[0]! }, nonce: ++focusNonce },
    }));
    return items.length;
  }
  schematicStore.set((st) => ({ ...st, lineItems: [], notice: `Nothing in the schematic comes from line ${line} of this file.` }));
  return 0;
}
