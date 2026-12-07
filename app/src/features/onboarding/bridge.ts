// The wizard's Tauri bridge: the only place that calls `invoke`. Every response is validated,
// and tests swap the whole thing with `setOnboardingBridge` (no Tauri needed).

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

import { parseChange, parseDetect, parseDrives, parseEverything, parseDiag, parseEnable, parsePdks, parseProgress, parseState, parseUpdate } from "./model.ts";
import type { ChangeReport, Detect, Drive, EverythingReport, DiagSummary, EnableOutcome, PdkInfo, Progress, UpdateInfo, WizardState } from "./model.ts";

export interface OnboardingBridge {
  loadState(): Promise<WizardState>;
  saveState(state: WizardState): Promise<WizardState>;
  detect(root: string | null): Promise<Detect>;
  toolsInstall(): Promise<void>;
  wslEnable(): Promise<EnableOutcome>;
  engineImport(rootfs: string, version: string): Promise<ChangeReport>;
  enginePull(image: string): Promise<ChangeReport>;
  pdkList(): Promise<PdkInfo[]>;
  pdkInstall(name: string): Promise<void>;
  /** Downloads and imports the pinned engine on `drive` (null: the tools folder), then installs `pdks` into it. */
  setupEverything(drive: string | null, pdks: string[]): Promise<EverythingReport>;
  /** Local drives, most free space first. */
  drives(): Promise<Drive[]>;
  cancel(): Promise<void>;
  diagnostics(includeSources: boolean, project: string | null): Promise<DiagSummary>;
  updateCheck(): Promise<UpdateInfo>;
  updateInstall(): Promise<void>;
  /** The native file picker for the engine rootfs. Null when cancelled. */
  pickRootfs(): Promise<string | null>;
  onProgress(cb: (p: Progress) => void): Promise<() => void>;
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

const nothing = () => undefined;

export const tauriOnboardingBridge: OnboardingBridge = {
  loadState: () => call("onboarding_state_load", {}, parseState),
  saveState: (state) => call("onboarding_state_save", { state }, parseState),
  detect: (root) => call("onboarding_detect", { root }, parseDetect),
  toolsInstall: () => call("onboarding_tools_install", {}, nothing),
  wslEnable: () => call("onboarding_wsl_enable", {}, parseEnable),
  engineImport: (rootfs, version) => call("onboarding_engine_import", { rootfs, version }, parseChange),
  enginePull: (image) => call("onboarding_engine_pull", { image }, parseChange),
  pdkList: () => call("onboarding_pdk_list", {}, parsePdks),
  pdkInstall: (name) => call("onboarding_pdk_install", { name }, nothing),
  setupEverything: (drive, pdks) => call("onboarding_setup_everything", { drive, pdks }, parseEverything),
  drives: () => call("onboarding_drives", {}, parseDrives),
  cancel: () => call("onboarding_cancel", {}, nothing),
  diagnostics: (includeSources, project) => call("onboarding_diagnostics", { includeSources, project }, parseDiag),
  updateCheck: () => call("update_check", {}, parseUpdate),
  updateInstall: () => call("update_install", {}, nothing),
  pickRootfs: async () => {
    const picked = await open({ multiple: false, title: "Choose the engine rootfs archive", filters: [{ name: "Rootfs archive", extensions: ["gz", "tgz", "tar", "xz"] }] });
    return typeof picked === "string" ? picked : null;
  },
  onProgress: (cb) => listen<unknown>("onboarding://progress", (e) => cb(parseProgress(e.payload))),
};

let current: OnboardingBridge = tauriOnboardingBridge;

/** Replaces the implementation (tests). */
export function setOnboardingBridge(next: OnboardingBridge): void {
  current = next;
}

export const onboardingBridge = (): OnboardingBridge => current;
