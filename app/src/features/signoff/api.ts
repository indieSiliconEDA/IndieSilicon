// Public API of the signoff feature: the page's state and the "Explain" bridge to the agent.
//
//   signoffStore / useSignoff(select)   the loaded report, the inputs, loading and error
//   loadSignoff()                       reads the reports of a flow run (nothing runs)
//   explainCheck(check)                 asks the agent panel about one check

import { createStore, useStore } from "../../core/store.ts";
import { askAgent } from "../agent/api.ts";
import { getProjectRoot } from "../project/api.ts";
import { signoffBridge } from "./bridge.ts";
import { explainCheckMessage } from "./explain.ts";
import { resetSelection } from "./selection.ts";
import type { Check, SignoffReport } from "./types.ts";

export interface SignoffState {
  report: SignoffReport | null;
  /** Empty = the latest flow run of the open project. */
  runDir: string;
  /** Empty = `[pdk] name` of indie.toml. */
  pdk: string;
  loading: boolean;
  error: string | null;
}

const initial = (): SignoffState => ({ report: null, runDir: "", pdk: "", loading: false, error: null });

export const signoffStore = createStore<SignoffState>(initial());

export function useSignoff<S>(select: (s: SignoffState) => S): S {
  return useStore(signoffStore, select);
}

export function setInputs(inputs: Partial<Pick<SignoffState, "runDir" | "pdk">>): void {
  signoffStore.set((s) => ({ ...s, ...inputs }));
}

let seq = 0;

export async function loadSignoff(): Promise<void> {
  const mine = ++seq;
  const { runDir, pdk } = signoffStore.get();
  signoffStore.set((s) => ({ ...s, loading: true, error: null }));
  try {
    const report = await signoffBridge.collect({ root: getProjectRoot(), runDir: runDir.trim(), pdk: pdk.trim() });
    if (mine === seq) signoffStore.set((s) => ({ ...s, report, loading: false }));
  } catch (e) {
    if (mine === seq) signoffStore.set((s) => ({ ...s, loading: false, error: e instanceof Error ? e.message : String(e) }));
  }
}

export function explainCheck(check: Check): Promise<void> {
  const report = signoffStore.get().report;
  return report ? askAgent(explainCheckMessage(report, check)) : Promise.resolve();
}

export function resetSignoffState(): void {
  seq++;
  resetSelection();
  signoffStore.set(initial());
}
