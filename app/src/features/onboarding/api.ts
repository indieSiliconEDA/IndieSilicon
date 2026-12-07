// The wizard's state and the actions behind its buttons. Every system change is one explicit
// action started by a click; each one records its result in the persisted wizard state, so the
// wizard resumes where it stopped (also after Windows restarted).

import { createStore } from "../../core/store.ts";
import { openTab } from "../../core/tabs.ts";
import { getProjectRoot, openNewProject } from "../project/api.ts";
import { getSettings, saveSettings } from "../settings/api.ts";
import { onboardingBridge } from "./bridge.ts";
import { FRESH_STATE, applyDetect, setStep } from "./model.ts";
import type { DiagSummary, Detect, Drive, EnableOutcome, PdkInfo, Progress, StepId, UpdateInfo, WizardState } from "./model.ts";

export const WIZARD_TAB = { id: "onboarding", kind: "onboarding", title: "Set up IndieSilicon" } as const;

export interface WizardUi {
  loaded: boolean;
  state: WizardState;
  detect: Detect | null;
  detecting: boolean;
  /** The step whose action is running. */
  busy: StepId | "everything" | null;
  progress: Progress | null;
  /** The last lines of progress text of the running step. */
  log: string[];
  error: string | null;
  wslResult: EnableOutcome | null;
  pdks: PdkInfo[];
  diag: DiagSummary | null;
  update: UpdateInfo | null;
}

const initial: WizardUi = { loaded: false, state: FRESH_STATE, detect: null, detecting: false, busy: null, progress: null, log: [], error: null, wslResult: null, pdks: [], diag: null, update: null };
export const wizardStore = createStore<WizardUi>(initial);

export const resetWizard = (): void => wizardStore.set(initial);
const patch = (p: Partial<WizardUi>): void => wizardStore.set((s) => ({ ...s, ...p }));
const msg = (e: unknown): string => (e instanceof Error ? e.message : String(e));

export const openWizard = (): void => openTab(WIZARD_TAB);

async function persist(state: WizardState): Promise<void> {
  patch({ state });
  try {
    patch({ state: await onboardingBridge().saveState(state) });
  } catch (e) {
    patch({ error: `The wizard could not save its progress: ${msg(e)}` });
  }
}

/** Loads the saved state, looks at the machine, and settles what can be settled by itself. */
export async function loadWizard(): Promise<void> {
  try {
    patch({ state: await onboardingBridge().loadState(), loaded: true, error: null });
  } catch (e) {
    patch({ loaded: true, error: `The saved wizard state could not be read: ${msg(e)}` });
  }
  await refreshDetect();
}

export async function refreshDetect(): Promise<void> {
  patch({ detecting: true, error: null });
  try {
    const detect = await onboardingBridge().detect(getProjectRoot());
    const before = wizardStore.get().state;
    const after = applyDetect(before, detect);
    patch({ detect, detecting: false });
    if (after !== before) await persist(after);
  } catch (e) {
    patch({ detecting: false, error: `This computer could not be checked: ${msg(e)}` });
  }
}

export async function markStep(id: StepId, status: "done" | "skipped" | "failed", message: string | null = null): Promise<void> {
  await persist(setStep(wizardStore.get().state, id, status, message));
}

/** Runs one action as the active step: progress events show while it runs, a failure is recorded. */
async function runStep<T>(id: StepId | "everything", work: () => Promise<T>, onOk: (r: T) => Promise<void> | void): Promise<void> {
  if (wizardStore.get().busy) return;
  patch({ busy: id, progress: null, log: [], error: null });
  const off = await onboardingBridge().onProgress((p) => {
    wizardStore.set((s) => ({ ...s, progress: p, log: [...s.log, p.text].slice(-6) }));
  });
  try {
    const r = await work();
    patch({ busy: null });
    await onOk(r);
  } catch (e) {
    const m = msg(e);
    patch({ busy: null, error: m === "cancelled" ? "Cancelled. Nothing needs undoing; you can start the step again." : m });
    // A failed one-click setup leaves the engine step open, so the manual options stay offered.
    await markStep(id === "everything" ? "engine" : id, "failed", m.slice(0, 300));
  } finally {
    off();
    patch({ busy: null });
  }
}

export const cancelStep = (): Promise<void> => onboardingBridge().cancel().catch(() => undefined);

export const installTools = (): Promise<void> =>
  runStep("tools", () => onboardingBridge().toolsInstall(), async () => {
    await markStep("tools", "done", null);
    await refreshDetect();
  });

/** Only ever called from the "Turn on WSL2" button. */
export const enableWsl = (): Promise<void> =>
  runStep("wsl", () => onboardingBridge().wslEnable(), async (r) => {
    patch({ wslResult: r });
    if (!r.ok) {
      await markStep("wsl", "failed", r.needs_admin ? "Needs an administrator terminal" : "WSL2 could not be turned on");
      return;
    }
    // Enabled; Windows has to restart. The pending flag is what makes the wizard resume.
    await persist({ ...setStep(wizardStore.get().state, "wsl", "failed", "Restart Windows to finish"), wsl_reboot_pending: r.needs_reboot });
  });

export const pickRootfs = (): Promise<string | null> => onboardingBridge().pickRootfs();

/** The new engine becomes the one the backends use (the same setting as Settings, Tools and backends). */
async function useEngine(kind: "wsl" | "docker", name: string): Promise<void> {
  const s = getSettings();
  await saveSettings(kind === "wsl" ? { ...s, wsl_distro: name } : { ...s, docker_image: name });
}

/** One click: the pinned engine and every Fab PDK. Marks the engine and PDK steps done. */
export const loadDrives = (): Promise<Drive[]> => onboardingBridge().drives();

export const setupEverything = (drive: string | null, pdks: string[]): Promise<void> =>
  runStep("everything", () => onboardingBridge().setupEverything(drive, pdks), async (r) => {
    await useEngine("wsl", r.engine);
    await markStep("engine", "done", r.engine);
    if (r.pdks.length > 0) await markStep("pdk", "done", r.pdks.join(", "));
    await loadPdks();
    await refreshDetect();
  });

export const importEngine = (rootfs: string, version: string): Promise<void> =>
  runStep("engine", () => onboardingBridge().engineImport(rootfs, version), async (r) => {
    await useEngine("wsl", r.engine.name);
    await markStep("engine", "done", r.engine.name);
    await refreshDetect();
  });

export const pullEngine = (image: string): Promise<void> =>
  runStep("engine", () => onboardingBridge().enginePull(image), async (r) => {
    await useEngine("docker", r.engine.name);
    await markStep("engine", "done", r.engine.name);
    await refreshDetect();
  });

export async function loadPdks(): Promise<void> {
  try {
    patch({ pdks: await onboardingBridge().pdkList() });
  } catch (e) {
    patch({ error: msg(e) });
  }
}

export const installPdk = (name: string): Promise<void> =>
  runStep("pdk", () => onboardingBridge().pdkInstall(name), async () => {
    await markStep("pdk", "done", name);
    await loadPdks();
  });

/** Opens the New Project dialog (the project itself is created by the shell's own form). */
export async function startProject(): Promise<void> {
  openNewProject();
  await markStep("project", "done", null);
}

export async function saveDiagnostics(includeSources: boolean): Promise<void> {
  patch({ error: null, diag: null });
  try {
    patch({ diag: await onboardingBridge().diagnostics(includeSources, includeSources ? getProjectRoot() : null) });
  } catch (e) {
    patch({ error: `The diagnostics file could not be written: ${msg(e)}` });
  }
}

export async function checkUpdates(): Promise<void> {
  patch({ error: null });
  try {
    patch({ update: await onboardingBridge().updateCheck() });
  } catch (e) {
    patch({ error: msg(e) });
  }
}

export async function installUpdate(): Promise<void> {
  try {
    await onboardingBridge().updateInstall();
  } catch (e) {
    patch({ error: msg(e) });
  }
}

/** "Finish" and "Not now" both end the automatic opening; the wizard stays reachable from the command palette. */
export const finishWizard = (): Promise<void> => persist({ ...wizardStore.get().state, completed: true });

/** Start-up: opens the wizard until it has been finished or dismissed. */
export async function startOnboarding(): Promise<void> {
  await loadWizard();
  if (!wizardStore.get().state.completed) openWizard();
}
