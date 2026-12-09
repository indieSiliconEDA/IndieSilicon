// Export to Tiny Tapeout in one click (ADR-021):
//   openTinyTapeout()   opens the tab and reads the project's PDK and git origin
//   prepareExport()     saves the editors, proposes the wrapper, info.yaml and the rest (nothing written)
//   approveExport()     writes and commits the approved proposal (never a push), then runs the export
//   cancelExport()      drops the proposal, or cancels the running prepare or export (rule 6)

import { createStore, useStore } from "../../core/store.ts";
import { openTab } from "../../core/tabs.ts";
import { saveAll } from "../editor/api.ts";
import { shareToCommunity } from "../home/api.ts";
import { getProjectRoot } from "../project/api.ts";
import { tapeoutBridge, type Outcome, type Prepared, type TtStatus } from "./bridge.ts";

export const TT_TAB = { id: "tinytapeout", kind: "tinytapeout", title: "Tiny Tapeout" } as const;
/** The PDKs Tiny Tapeout builds on (indie-tapeout's shuttle list; Rust checks again). */
export const TT_PDKS = ["sky130A", "ihp-sg13g2", "gf180mcuD"];
const MAX_LOG = 400;

export type Phase = "idle" | "preparing" | "review" | "applying" | "exporting" | "done" | "failed";

export interface TtState {
  root: string | null;
  status: TtStatus | null;
  remote: string;
  phase: Phase;
  prepared: Prepared | null;
  steps: string[];
  log: string[];
  outcome: Outcome | null;
  error: string | null;
}

const initial = (): TtState => ({ root: null, status: null, remote: "", phase: "idle", prepared: null, steps: [], log: [], outcome: null, error: null });

export const ttStore = createStore<TtState>(initial());
export const useTt = (): TtState => useStore(ttStore);

const busy = (p: Phase) => p === "preparing" || p === "applying" || p === "exporting";
const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

export async function openTinyTapeout(): Promise<void> {
  openTab({ ...TT_TAB });
  const root = getProjectRoot();
  if (!root || busy(ttStore.get().phase)) return;
  ttStore.set({ ...initial(), root });
  try {
    const status = await tapeoutBridge.status(root);
    ttStore.set((s) => (s.root === root ? { ...s, status, remote: status.origin ?? "" } : s));
  } catch (e) {
    ttStore.set((s) => ({ ...s, phase: "failed", error: message(e) }));
  }
}

export const setRemote = (remote: string): void => ttStore.set((s) => ({ ...s, remote }));

export async function prepareExport(): Promise<void> {
  const { root, remote, phase } = ttStore.get();
  if (!root || busy(phase)) return;
  ttStore.set((s) => ({ ...s, phase: "preparing", prepared: null, outcome: null, error: null, steps: [], log: [] }));
  try {
    await saveAll();
    const prepared = await tapeoutBridge.prepare(root, remote.trim() || null);
    ttStore.set((s) => ({ ...s, phase: "review", prepared, remote: prepared.remote }));
  } catch (e) {
    ttStore.set((s) => ({ ...s, phase: "failed", error: message(e) }));
  }
}

export async function approveExport(): Promise<void> {
  const { root, phase } = ttStore.get();
  if (!root || phase !== "review") return;
  ttStore.set((s) => ({ ...s, phase: "applying" }));
  const off = await tapeoutBridge.onEvent((ev) =>
    ttStore.set((s) => (ev.kind === "step" ? { ...s, steps: [...s.steps, ev.text] } : { ...s, log: [...s.log, ev.text].slice(-MAX_LOG) })),
  );
  try {
    await tapeoutBridge.apply(root);
    ttStore.set((s) => ({ ...s, phase: "exporting" }));
    const outcome = await tapeoutBridge.export(root);
    ttStore.set((s) => ({ ...s, phase: "done", outcome }));
  } catch (e) {
    ttStore.set((s) => ({ ...s, phase: "failed", error: message(e) }));
  } finally {
    off();
  }
}

export async function cancelExport(): Promise<void> {
  const { phase } = ttStore.get();
  if (phase === "review") ttStore.set((s) => ({ ...s, phase: "idle", prepared: null }));
  else if (phase === "preparing" || phase === "exporting") await tapeoutBridge.cancel();
}

export async function shareExport(): Promise<void> {
  try {
    await shareToCommunity();
  } catch (e) {
    ttStore.set((s) => ({ ...s, error: message(e) }));
  }
}

export async function revealPackage(): Promise<void> {
  const { root, outcome } = ttStore.get();
  if (!root || !outcome) return;
  try {
    await tapeoutBridge.reveal(root, outcome.package);
  } catch (e) {
    ttStore.set((s) => ({ ...s, error: message(e) }));
  }
}
