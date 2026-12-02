// A tiny observable store, enough for cross-feature state without a state library.
//
//   const counter = createStore({ n: 0 });
//   counter.set((s) => ({ ...s, n: s.n + 1 }));   // replace with a new object
//   const n = useStore(counter, (s) => s.n);       // re-renders when the selection changes

import { useRef, useSyncExternalStore } from "react";

export interface Store<T> {
  get(): T;
  /** Replaces the state. Pass a new object; mutating in place won't notify. */
  set(next: T | ((prev: T) => T)): void;
  subscribe(listener: () => void): () => void;
}

export function createStore<T>(initial: T): Store<T> {
  let state = initial;
  const listeners = new Set<() => void>();
  return {
    get: () => state,
    set(next) {
      const value = typeof next === "function" ? (next as (prev: T) => T)(state) : next;
      if (Object.is(value, state)) return;
      state = value;
      for (const l of [...listeners]) l();
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}

/** Subscribes a component to (a selection of) a store. */
export function useStore<T, S = T>(store: Store<T>, select: (s: T) => S = (s) => s as unknown as S): S {
  // `select` may build a new value on every call; cache by input state, and keep the
  // previous value while the selection is shallow-equal, so useSyncExternalStore sees a
  // stable snapshot until something really changed.
  const cache = useRef<{ state: T; value: S } | null>(null);
  const getSnapshot = () => {
    const state = store.get();
    const prev = cache.current;
    if (prev && Object.is(prev.state, state)) return prev.value;
    const value = select(state);
    const keep = prev && shallowEqual(prev.value, value) ? prev.value : value;
    cache.current = { state, value: keep };
    return keep;
  };
  return useSyncExternalStore(store.subscribe, getSnapshot, getSnapshot);
}

function shallowEqual(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  if (typeof a !== "object" || typeof b !== "object" || a === null || b === null) return false;
  if (Array.isArray(a) !== Array.isArray(b)) return false;
  const ka = Object.keys(a);
  const kb = Object.keys(b);
  if (ka.length !== kb.length) return false;
  return ka.every((k) => Object.is((a as Record<string, unknown>)[k], (b as Record<string, unknown>)[k]));
}

/** localStorage that never throws (private windows, blocked storage, tests). */
export const safeStorage = {
  get(key: string): string | null {
    try {
      return localStorage.getItem(key);
    } catch {
      return null;
    }
  },
  set(key: string, value: string): void {
    try {
      localStorage.setItem(key, value);
    } catch {
      /* ignore */
    }
  },
};
