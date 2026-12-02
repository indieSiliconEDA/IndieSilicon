// Public API of the flow config editor. It edits `[flow.config]` of indie.toml (ADR-003: the file
// stays the source of truth). Reads and writes go through the project file commands
// (`api.readFile`/`api.writeFile`, containment-checked); Rust only edits and checks text, so
// comments and formatting of the file survive.
//
//   configStore / useConfig(select)   page state
//   openFlowConfig()                  opens the tab and reads indie.toml
//   setValue(name, v) / resetValue(name) / discard()   the working copy (nothing is written)
//   saveConfig()                      writes the working copy
//   showTab("form" | "raw") / setRaw(text) / saveRaw()  the Raw tab: the whole indie.toml
//   rerunFromChange()                 runs the flow from the step the last save invalidated

import { createStore, useStore } from "../../core/store.ts";
import { openTab } from "../../core/tabs.ts";
import { api } from "../../ipc/index.ts";
import { saveAll } from "../editor/api.ts";
import { FLOW_TAB_ID, FLOW_TAB_KIND, loadFlow, runFlow } from "../flow/api.ts";
import { getProjectRoot } from "../project/api.ts";
import { configBridge } from "./bridge.ts";
import type { ConfigInfo, ConfigView, Invalidation, Issue } from "./types.ts";

export const CONFIG_TAB_KIND = "flow-config";
export const CONFIG_TAB_ID = "flow-config";
const MANIFEST = "indie.toml";

export interface ConfigState {
  root: string | null;
  info: ConfigInfo | null;
  /** indie.toml as last read or written. */
  text: string;
  /** `[flow.config]` of `text`. */
  saved: Record<string, unknown>;
  /** The working copy the form edits. */
  values: Record<string, unknown>;
  /** What saving the working copy would do: issues and the rerun point. */
  preview: ConfigView | null;
  /** Why the file could not be read or checked (broken TOML, unknown PDK, ...). */
  error: string | null;
  tab: "form" | "raw";
  /** Edited text of the Raw tab; null until the tab is used. */
  raw: string | null;
  /** The parser's message for `raw`, or the issues of its `[flow.config]`. */
  rawError: string | null;
  rawIssues: Issue[];
  filter: string;
  busy: boolean;
  /** Set by a save: the flow can rerun from here. */
  saved_change: Invalidation | null;
}

const initial = (): ConfigState => ({
  root: null,
  info: null,
  text: "",
  saved: {},
  values: {},
  preview: null,
  error: null,
  tab: "form",
  raw: null,
  rawError: null,
  rawIssues: [],
  filter: "",
  busy: false,
  saved_change: null,
});

export const configStore = createStore<ConfigState>(initial());

export function useConfig<S>(select: (s: ConfigState) => S): S {
  return useStore(configStore, select);
}

export function resetConfig(): void {
  generation++;
  configStore.set(initial());
}

let generation = 0;

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function deepEqual(a: unknown, b: unknown): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

/** What saving `values` over `saved` means for the file: keys to set and keys to remove. */
export function diffConfig(saved: Record<string, unknown>, values: Record<string, unknown>) {
  const set: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(values)) if (!(k in saved) || !deepEqual(saved[k], v)) set[k] = v;
  const unset = Object.keys(saved).filter((k) => !(k in values));
  return { set, unset };
}

export function isDirty(s: ConfigState): boolean {
  const { set, unset } = diffConfig(s.saved, s.values);
  return Object.keys(set).length > 0 || unset.length > 0 || (s.raw !== null && s.raw !== s.text);
}

export function openFlowConfig(): void {
  openTab({ id: CONFIG_TAB_ID, kind: CONFIG_TAB_KIND, title: "Flow config" });
}

/** Reads indie.toml and the variables of its engine. Drops the working copy. */
export async function loadConfig(): Promise<void> {
  const root = getProjectRoot();
  const gen = ++generation;
  if (!root) {
    configStore.set(initial());
    return;
  }
  configStore.set((s) => ({ ...s, root, busy: true, error: null }));
  try {
    await saveAll();
    const [info, text] = await Promise.all([configBridge.vars(root), api.readFile(MANIFEST)]);
    const view = await configBridge.check(info.engine, text);
    if (gen !== generation) return;
    configStore.set((s) => ({
      ...s,
      root,
      info,
      text,
      saved: view.config,
      values: { ...view.config },
      preview: null,
      raw: null,
      rawError: null,
      rawIssues: [],
      busy: false,
    }));
  } catch (e) {
    if (gen !== generation) return;
    configStore.set((s) => ({ ...s, root, busy: false, error: message(e) }));
  }
}

let previewSeq = 0;

/** Asks Rust what saving the working copy would do (issues, rerun point). */
async function refreshPreview(): Promise<void> {
  const st = configStore.get();
  if (!st.info) return;
  const { set, unset } = diffConfig(st.saved, st.values);
  const seq = ++previewSeq;
  if (Object.keys(set).length === 0 && unset.length === 0) {
    configStore.set((s) => ({ ...s, preview: null }));
    return;
  }
  try {
    const view = await configBridge.edit(st.info.engine, st.text, set, unset);
    if (seq === previewSeq) configStore.set((s) => ({ ...s, preview: view, error: null }));
  } catch (e) {
    if (seq === previewSeq) configStore.set((s) => ({ ...s, preview: null, error: message(e) }));
  }
}

export function setValue(name: string, value: unknown): void {
  configStore.set((s) => ({ ...s, values: { ...s.values, [name]: value }, saved_change: null }));
  void refreshPreview();
}

/** Back to the default: the key leaves `[flow.config]` when saved. */
export function resetValue(name: string): void {
  configStore.set((s) => {
    const values = { ...s.values };
    delete values[name];
    return { ...s, values, saved_change: null };
  });
  void refreshPreview();
}

export function setFilter(filter: string): void {
  configStore.set((s) => ({ ...s, filter }));
}

export function discard(): void {
  previewSeq++;
  configStore.set((s) => ({ ...s, values: { ...s.saved }, preview: null, raw: null, rawError: null, rawIssues: [] }));
}

/** Writes the working copy into indie.toml. Refuses while a value has a type error. */
export async function saveConfig(): Promise<boolean> {
  const st = configStore.get();
  if (!st.info || st.busy) return false;
  configStore.set((s) => ({ ...s, busy: true }));
  try {
    await saveAll();
    // Re-read so edits made elsewhere since the last load are not lost.
    const fresh = await api.readFile(MANIFEST);
    const { set, unset } = diffConfig(st.saved, st.values);
    const view = await configBridge.edit(st.info.engine, fresh, set, unset);
    const bad = view.issues.find((i) => i.level === "error" && i.name in set);
    if (bad) {
      configStore.set((s) => ({ ...s, busy: false, preview: view, error: `${bad.name}: ${bad.message}` }));
      return false;
    }
    await api.writeFile(MANIFEST, view.text);
    configStore.set((s) => ({ ...s, busy: false, error: null, saved_change: view.invalidation }));
    const keep = configStore.get().saved_change;
    await loadConfig();
    configStore.set((s) => ({ ...s, saved_change: keep }));
    return true;
  } catch (e) {
    configStore.set((s) => ({ ...s, busy: false, error: message(e) }));
    return false;
  }
}

// ---- Raw tab ----------------------------------------------------------------------------

export function showTab(tab: "form" | "raw"): void {
  const st = configStore.get();
  // The Raw tab starts from the file with the form's pending changes applied.
  if (tab === "raw" && st.raw === null) setRaw(st.preview?.text ?? st.text);
  configStore.set((s) => ({ ...s, tab }));
}

let rawSeq = 0;

export function setRaw(text: string): void {
  const info = configStore.get().info;
  configStore.set((s) => ({ ...s, raw: text }));
  if (!info) return;
  const seq = ++rawSeq;
  configBridge.check(info.engine, text).then(
    (v) => seq === rawSeq && configStore.set((s) => ({ ...s, rawError: null, rawIssues: v.issues })),
    (e) => seq === rawSeq && configStore.set((s) => ({ ...s, rawError: message(e), rawIssues: [] })),
  );
}

export async function saveRaw(): Promise<boolean> {
  const st = configStore.get();
  if (st.raw === null || st.rawError || st.busy) return false;
  const bad = st.rawIssues.find((i) => i.level === "error");
  if (bad) return false;
  configStore.set((s) => ({ ...s, busy: true }));
  try {
    await api.writeFile(MANIFEST, st.raw);
    await loadConfig();
    return true;
  } catch (e) {
    configStore.set((s) => ({ ...s, busy: false, error: message(e) }));
    return false;
  }
}

/** Runs the flow from the step the last save invalidated (6A's `--from` semantics). */
export async function rerunFromChange(): Promise<void> {
  const from = configStore.get().saved_change?.from;
  if (!from) return;
  openTab({ id: FLOW_TAB_ID, kind: FLOW_TAB_KIND, title: "Flow" });
  await loadFlow();
  await runFlow({ from });
}
