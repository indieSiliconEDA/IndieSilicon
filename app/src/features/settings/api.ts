// Public API of the settings feature. Other features import from here (for example the
// terminal reads the font), never from its components.

import { createStore, useStore } from "../../core/store.ts";
import { settingsBridge } from "./bridge.ts";
import { DEFAULT_SETTINGS } from "./types.ts";
import type { KeyStatus, Settings } from "./types.ts";
import { isValid, normalizeSettings, validateSettings } from "./validate.ts";

export interface SettingsState {
  settings: Settings;
  /** True once the file was read (or reading failed and the defaults are in use). */
  loaded: boolean;
  warnings: string[];
  path: string | null;
  saving: boolean;
  error: string | null;
  /** Counts successful saves, so views can re-check things after one. */
  savedCount: number;
}

export const settingsStore = createStore<SettingsState>({
  settings: DEFAULT_SETTINGS,
  loaded: false,
  warnings: [],
  path: null,
  saving: false,
  error: null,
  savedCount: 0,
});

export function useSettings(): Settings {
  return useStore(settingsStore, (s) => s.settings);
}

export function getSettings(): Settings {
  return settingsStore.get().settings;
}

const appliedListeners = new Set<(prev: Settings, next: Settings) => void>();

/** Called whenever settings were loaded or saved. Returns an unsubscribe. */
export function onSettingsApplied(cb: (prev: Settings, next: Settings) => void): () => void {
  appliedListeners.add(cb);
  return () => appliedListeners.delete(cb);
}

function setSettings(next: Settings, extra: Partial<SettingsState>): void {
  const prev = settingsStore.get().settings;
  settingsStore.set((s) => ({ ...s, ...extra, settings: next }));
  for (const l of [...appliedListeners]) l(prev, next);
}

function messageOf(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** Reads the settings file (validated by Rust: invalid fields come back as defaults + warnings). */
export async function loadSettings(): Promise<void> {
  try {
    const loaded = await settingsBridge.load();
    setSettings(loaded.settings, { loaded: true, warnings: loaded.warnings, path: loaded.path, error: null });
  } catch (e) {
    // Keep running on the defaults; the settings page shows why.
    setSettings(DEFAULT_SETTINGS, { loaded: true, warnings: [], error: `Could not load settings: ${messageOf(e)}` });
  }
}

/** Validates and saves. Resolves false (with `error` set) when the settings are invalid or the write failed. */
export async function saveSettings(next: Settings): Promise<boolean> {
  const wanted = normalizeSettings(next);
  if (!isValid(wanted)) {
    settingsStore.set((s) => ({ ...s, error: Object.values(validateSettings(wanted)).join(" ") }));
    return false;
  }
  settingsStore.set((s) => ({ ...s, saving: true, error: null }));
  try {
    const saved = await settingsBridge.save(wanted);
    setSettings(saved.settings, {
      saving: false,
      warnings: [],
      path: saved.path,
      error: null,
      savedCount: settingsStore.get().savedCount + 1,
    });
    return true;
  } catch (e) {
    settingsStore.set((s) => ({ ...s, saving: false, error: `Could not save settings: ${messageOf(e)}` }));
    return false;
  }
}

/** True when a change affects which tools are found (so the open project must be re-probed). */
export function backendSettingsChanged(prev: Settings, next: Settings): boolean {
  return prev.wsl_distro !== next.wsl_distro || prev.docker_image !== next.docker_image || prev.tool_path_extras.join("\n") !== next.tool_path_extras.join("\n");
}

// ---- API key ---------------------------------------------------------------------------------
// The key is typed in the settings page and goes straight to the Rust side. The webview never
// receives it back, only whether one is configured.

export interface KeyState {
  status: KeyStatus | null;
  busy: boolean;
  /** Result of the last set/clear, or the reason it failed. */
  message: { kind: "ok" | "error"; text: string } | null;
}

export const keyStore = createStore<KeyState>({ status: null, busy: false, message: null });

const keyChangedListeners = new Set<() => void>();

/** Called after the key was set or cleared (the AI panel re-checks its status). */
export function onKeyChanged(cb: () => void): () => void {
  keyChangedListeners.add(cb);
  return () => keyChangedListeners.delete(cb);
}

export async function refreshKeyStatus(): Promise<void> {
  try {
    const status = await settingsBridge.keyStatus();
    keyStore.set((s) => ({ ...s, status }));
  } catch (e) {
    keyStore.set((s) => ({ ...s, message: { kind: "error", text: `Could not check the keychain: ${messageOf(e)}` } }));
  }
}

export async function saveKey(key: string): Promise<boolean> {
  if (key.trim() === "") {
    keyStore.set((s) => ({ ...s, message: { kind: "error", text: "Paste a key first." } }));
    return false;
  }
  keyStore.set((s) => ({ ...s, busy: true, message: null }));
  try {
    const status = await settingsBridge.keySet(key);
    keyStore.set({ status, busy: false, message: { kind: "ok", text: "Key saved to the OS keychain." } });
    for (const l of [...keyChangedListeners]) l();
    return true;
  } catch (e) {
    keyStore.set((s) => ({ ...s, busy: false, message: { kind: "error", text: `Could not save the key: ${messageOf(e)}` } }));
    return false;
  }
}

export async function clearKey(): Promise<boolean> {
  keyStore.set((s) => ({ ...s, busy: true, message: null }));
  try {
    const status = await settingsBridge.keyClear();
    const text = status.has_key ? "Removed the keychain entry. ANTHROPIC_API_KEY is still set in the environment." : "Key removed.";
    keyStore.set({ status, busy: false, message: { kind: "ok", text } });
    for (const l of [...keyChangedListeners]) l();
    return true;
  } catch (e) {
    keyStore.set((s) => ({ ...s, busy: false, message: { kind: "error", text: `Could not remove the key: ${messageOf(e)}` } }));
    return false;
  }
}

/** Test helper. */
export function resetSettingsState(): void {
  settingsStore.set({ settings: DEFAULT_SETTINGS, loaded: false, warnings: [], path: null, saving: false, error: null, savedCount: 0 });
  keyStore.set({ status: null, busy: false, message: null });
  appliedListeners.clear();
  keyChangedListeners.clear();
}
