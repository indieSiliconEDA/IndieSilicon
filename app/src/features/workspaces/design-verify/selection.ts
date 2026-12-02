// What the inspector shows: the one thing the user selected last (a test, a Verify step or a problem).
// A plain store, no logic: the browsers write it, the inspectors read it.

import { createStore, useStore } from "../../../core/store.ts";
import type { Problem } from "../../problems/api.ts";

export type Subject = { kind: "test"; id: string } | { kind: "check"; id: string } | { kind: "problem"; problem: Problem };

export const subjectStore = createStore<Subject | null>(null);

export const useSubject = (): Subject | null => useStore(subjectStore);
export const selectTest = (id: string): void => subjectStore.set({ kind: "test", id });
export const selectCheck = (id: string): void => subjectStore.set({ kind: "check", id });
export const selectProblem = (problem: Problem): void => subjectStore.set({ kind: "problem", problem });
export const clearSubject = (): void => subjectStore.set(null);
