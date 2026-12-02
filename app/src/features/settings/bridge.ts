// The settings feature's Tauri bridge. Like the shell's `ipc/bridge.ts` it is the only place
// that calls `invoke`, validates every response, and can be swapped in tests.
//
// The API key is only ever sent *to* Rust (`keySet`). No call returns it.

import { invoke } from "@tauri-apps/api/core";

import { parseDoctorReport } from "../../ipc/parse.ts";
import type { DoctorReport } from "../../ipc/types.ts";
import type { KeyStatus, LoadedSettings, Settings } from "./types.ts";
import { parseKeyStatus, parseLoaded, parseStringList } from "./validate.ts";

export interface SettingsBridge {
  load(): Promise<LoadedSettings>;
  save(settings: Settings): Promise<LoadedSettings>;
  wslDistros(): Promise<string[]>;
  /** Probes backends and tools with the current settings (and the open project's [backends]). */
  doctor(root: string | null): Promise<DoctorReport>;
  keyStatus(): Promise<KeyStatus>;
  keySet(key: string): Promise<KeyStatus>;
  keyClear(): Promise<KeyStatus>;
}

async function call<T>(cmd: string, args: Record<string, unknown>, parse: (v: unknown) => T): Promise<T> {
  let raw: unknown;
  try {
    raw = await invoke(cmd, args);
  } catch (e) {
    // Tauri rejects with the string the Rust command returned.
    throw new Error(e instanceof Error ? e.message : String(e));
  }
  return parse(raw);
}

export const tauriSettingsBridge: SettingsBridge = {
  load: () => call("settings_load", {}, parseLoaded),
  save: (settings) => call("settings_save", { settings }, parseLoaded),
  wslDistros: () => call("settings_wsl_distros", {}, (v) => parseStringList(v, "settings_wsl_distros")),
  doctor: (root) => call("settings_doctor", { root }, parseDoctorReport),
  keyStatus: () => call("api_key_status", {}, parseKeyStatus),
  keySet: (key) => call("api_key_set", { key }, parseKeyStatus),
  keyClear: () => call("api_key_clear", {}, parseKeyStatus),
};

let current: SettingsBridge = tauriSettingsBridge;

/** Replaces the implementation (tests). */
export function setSettingsBridge(next: SettingsBridge): void {
  current = next;
}

/** Delegating handle so importers keep working after `setSettingsBridge`. */
export const settingsBridge: SettingsBridge = {
  load: () => current.load(),
  save: (s) => current.save(s),
  wslDistros: () => current.wslDistros(),
  doctor: (r) => current.doctor(r),
  keyStatus: () => current.keyStatus(),
  keySet: (k) => current.keySet(k),
  keyClear: () => current.keyClear(),
};
