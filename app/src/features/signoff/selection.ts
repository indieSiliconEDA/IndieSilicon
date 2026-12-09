// Which check the signoff page shows, as a store, so the Analyze browser (left) and the inspector
// (right) drive and follow the same page. `kind` is the card; `scopes` remembers the corner or deck
// picked per kind. Nothing selected means "the page's default": the first card that needs attention.

import { createStore, useStore } from "../../core/store.ts";
import { activeCheck, groupChecks } from "./model.ts";
import type { Group } from "./model.ts";
import type { Check, CheckKind, SignoffReport } from "./types.ts";

export interface SignoffSelection {
  kind: CheckKind | null;
  scopes: Partial<Record<CheckKind, string>>;
}

const empty = (): SignoffSelection => ({ kind: null, scopes: {} });

export const selectionStore = createStore<SignoffSelection>(empty());

export function useSelection(): SignoffSelection {
  return useStore(selectionStore);
}

export function selectCheck(kind: CheckKind, scope?: string): void {
  selectionStore.set((s) => ({ kind, scopes: scope === undefined ? s.scopes : { ...s.scopes, [kind]: scope } }));
}

export function selectScope(kind: CheckKind, scope: string): void {
  selectionStore.set((s) => ({ ...s, scopes: { ...s.scopes, [kind]: scope } }));
}

export function resetSelection(): void {
  selectionStore.set(empty());
}

/**
 * The cards of the page, the browser and the inspector. The shuttle precheck is for fabrication, so a
 * report whose PDK is not manufacturable (Learning, rule 5) does not list it; the core's own field decides.
 */
export function visibleGroups(report: SignoffReport): Group[] {
  return groupChecks(report).filter((g) => report.manufacturable || g.kind !== "precheck");
}

/** The card the page shows: the picked one, else the first that did not pass, else the first. The shuttle precheck is never run by signoff, so it is never the default. */
export function shownGroup(groups: Group[], kind: CheckKind | null): Group | undefined {
  const real = groups.filter((g) => g.kind !== "precheck");
  return groups.find((g) => g.kind === kind) ?? real.find((g) => g.status !== "pass") ?? real[0] ?? groups[0];
}

/** The check the page is showing for `report` (and so the one the inspector describes). */
export function selectedCheck(report: SignoffReport, sel: SignoffSelection): Check | undefined {
  const group = shownGroup(visibleGroups(report), sel.kind);
  return group ? activeCheck(group, sel.scopes[group.kind]) : undefined;
}
