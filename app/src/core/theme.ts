// Light and dark theme. Colours live in CSS variables (styles/theme.css) selected by
// `data-theme` on <html>; features read `useTheme()` only when a library (Monaco, xterm)
// needs the mode in JavaScript. The user's choice (`ThemePref`) may be "system", which follows
// the OS colour scheme live; `themeStore` always holds the resolved mode.
// public/theme-init.js repeats the stored-value read so the right theme is set before first paint.

import { createStore, safeStorage, useStore } from "./store.ts";

export type Theme = "light" | "dark";
export type ThemePref = "system" | Theme;

const KEY = "indie.theme.v1";
const QUERY = "(prefers-color-scheme: light)";

/** `system` follows the OS colour scheme at the time it is resolved. */
export function resolveTheme(pref: ThemePref): Theme {
  if (pref === "light" || pref === "dark") return pref;
  try {
    return window.matchMedia(QUERY).matches ? "light" : "dark";
  } catch {
    return "dark";
  }
}

function stored(): ThemePref {
  const saved = safeStorage.get(KEY);
  return saved === "light" || saved === "dark" ? saved : "system";
}

export const themePrefStore = createStore<ThemePref>(stored());
export const themeStore = createStore<Theme>(resolveTheme(themePrefStore.get()));

function apply(theme: Theme): void {
  document.documentElement.dataset["theme"] = theme;
  document.documentElement.style.colorScheme = theme;
}

export function setThemePref(pref: ThemePref): void {
  themePrefStore.set(pref);
  safeStorage.set(KEY, pref);
  themeStore.set(resolveTheme(pref));
}

export function toggleTheme(): void {
  setThemePref(themeStore.get() === "dark" ? "light" : "dark");
}

export function useTheme(): Theme {
  return useStore(themeStore);
}

/** Applies the current theme to the document and keeps it in sync (also with the OS). Call once at startup. */
export function initTheme(): void {
  apply(themeStore.get());
  themeStore.subscribe(() => apply(themeStore.get()));
  try {
    window.matchMedia(QUERY).addEventListener("change", () => {
      if (themePrefStore.get() === "system") themeStore.set(resolveTheme("system"));
    });
  } catch {
    /* no matchMedia: the theme only changes when the user picks one */
  }
}
