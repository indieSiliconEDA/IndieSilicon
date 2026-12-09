// The first-run wizard against a fake bridge (no Tauri): every step, a failure, resume after a
// restart, the WSL2 restart step, cancel, accessibility (axe in jsdom; real contrast runs in
// `node scripts/ui-quality.mjs axe`), and a check that the bundle config lists no model weights.
// `fixtures/onboarding.json` is written by the Rust test, so the parsers cannot drift.

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import axe from "axe-core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { closeNewProject, newProjectStore } from "../project/api.ts";
import { resetSettingsState, settingsStore } from "../settings/api.ts";
import { setSettingsBridge } from "../settings/bridge.ts";
import { DEFAULT_SETTINGS } from "../settings/types.ts";
import { isTabOpen } from "../../core/tabs.ts";
import { WIZARD_TAB, finishWizard, loadWizard, openWizard, resetWizard, wizardStore } from "./api.ts";
import { setOnboardingBridge } from "./bridge.ts";
import type { OnboardingBridge } from "./bridge.ts";
import {
  FRESH_STATE,
  applyDetect,
  currentStep,
  parseDetect,
  parseDiag,
  parseEnable,
  parsePdks,
  parseProgress,
  parseState,
  parseUpdate,
  setStep,
  visibleSteps,
  wslView,
} from "./model.ts";
import type { Detect, Progress, WizardState } from "./model.ts";
import { WizardView } from "./WizardView.tsx";
import conf from "../../../src-tauri/tauri.conf.json";
import overlay from "../../../src-tauri/tauri.bundle.conf.json";

const fixtureModules = import.meta.glob("./fixtures/onboarding.json", { eager: true, import: "default" });
const fx = fixtureModules["./fixtures/onboarding.json"] as Record<string, unknown>;

const detect = (over: Partial<Detect> = {}): Detect => ({ ...parseDetect(fx["detect"]), ...over });
const tools = (up: boolean): Detect["tools"] => ({ pinned_version: "2026-11-26", current: null, up_to_date: up });
const NO_ENGINE = { current: null, previous: null };

interface Fake extends OnboardingBridge {
  disk: WizardState;
  detectNow: Detect;
  calls: string[];
  fail: Record<string, string>;
  push: (p: Progress) => void;
  hold: Record<string, () => void>;
}

function fake(d: Detect, state: WizardState = FRESH_STATE): Fake {
  let listener: ((p: Progress) => void) | null = null;
  const f: Fake = {
    disk: state,
    detectNow: d,
    calls: [],
    fail: {},
    hold: {},
    push: (p) => listener?.(p),
    loadState: async () => f.disk,
    saveState: async (s) => ((f.disk = s), s),
    detect: async () => f.detectNow,
    toolsInstall: () => act1("toolsInstall", async () => undefined),
    wslEnable: () => act1("wslEnable", async () => parseEnable(fx["enable"])),
    pdkList: async () => parsePdks(fx["pdks"]),
    pdkInstall: (n) => act1(`pdkInstall ${n}`, async () => undefined),
    setupEverything: (drive, pdks) => act1(`setupEverything ${drive} ${pdks.join(",")}`, async () => ({ engine: "indie-engine-1", pdks })),
    drives: async () => [{ path: "F:\\", free_bytes: 50e9, total_bytes: 500e9 }, { path: "C:\\", free_bytes: 20e9, total_bytes: 250e9 }],
    cancel: async () => void f.calls.push("cancel"),
    diagnostics: async (inc) => (f.calls.push(`diagnostics ${inc}`), parseDiag(fx["diagnostics"])),
    updateCheck: async () => parseUpdate({ configured: false, available: false, version: null, notes: null }),
    updateInstall: async () => undefined,
    onProgress: async (cb) => ((listener = cb), () => (listener = null)),
  };
  async function act1<T>(name: string, run: () => Promise<T>): Promise<T> {
    f.calls.push(name);
    const key = name.split(" ")[0] ?? name;
    if (f.fail[key]) throw new Error(f.fail[key]);
    await new Promise<void>((res) => (f.hold[key] ? (f.hold[key] = res) : res()));
    return run();
  }
  return f;
}

const WINDOWS_FRESH = detect({ wsl: "not_installed", tools: tools(false), engine: NO_ENGINE, docker: null });

beforeEach(() => {
  resetWizard();
  resetSettingsState();
  const saved: unknown[] = [];
  setSettingsBridge({
    load: async () => ({ settings: DEFAULT_SETTINGS, warnings: [], path: "x" }),
    save: async (s: unknown) => (saved.push(s), { settings: s, warnings: [], path: "x" }),
    wslDistros: async () => [],
    doctor: async () => ({ backends: [], tools: [] }),
    keyStatus: async () => ({ has_key: false, source: null, error: null }),
    keySet: async () => ({ has_key: false, source: null, error: null }),
    keyClear: async () => ({ has_key: false, source: null, error: null }),
  } as never);
  settingsStore.set((s) => ({ ...s, loaded: true }));
  closeNewProject();
});
afterEach(cleanup);

describe("parsers (JSON written by the Rust test)", () => {
  it("accept the Rust shapes", () => {
    expect(parseState(fx["state"]).wsl_reboot_pending).toBe(true);
    expect(parseState(fx["state"]).steps.wsl?.status).toBe("failed");
    expect(parseDetect(fx["detect"]).wsl).toBe("not_installed");
    expect(parseDetect(fx["detect"]).engine.current?.kind).toBe("wsl");
    expect(parseEnable(fx["enable"]).needs_reboot).toBe(true);
    expect(parsePdks(fx["pdks"])[0]?.class_label).toBe("Fab");
    expect(parseDiag(fx["diagnostics"]).sources_included).toBe(false);
    expect(parseUpdate(fx["update"]).available).toBe(true);
    expect(parseProgress(fx["progress"]).total).toBe(10);
  });
  it("reject wrong shapes with the field name", () => {
    expect(() => parseState({ version: 1, completed: false, steps: { bogus: { status: "done", message: null } }, wsl_reboot_pending: false })).toThrow(/unknown step/);
    expect(() => parseDetect({ ...(fx["detect"] as object), wsl: "maybe" })).toThrow(/Detect.wsl/);
  });
});

describe("the rules", () => {
  it("shows the WSL step on Windows only", () => {
    expect(visibleSteps("windows")).toContain("wsl");
    expect(visibleSteps("linux")).not.toContain("wsl");
    expect(visibleSteps("windows").at(-1)).toBe("done");
  });
  it("continues with the first step that is not done or skipped", () => {
    let s = FRESH_STATE;
    expect(currentStep(s, "windows")).toBe("check");
    s = setStep(s, "check", "done");
    expect(currentStep(s, "windows")).toBe("tools");
    s = setStep(setStep(s, "tools", "skipped"), "wsl", "failed", "restart");
    expect(currentStep(s, "windows")).toBe("wsl");
    // The engine has no page of its own ("Set up everything" installs it).
    expect(currentStep(s, "linux")).toBe("pdk");
  });
  it("a failed step is shown again", () => {
    expect(currentStep(setStep(FRESH_STATE, "check", "failed", "boom"), "linux")).toBe("check");
  });
  it("resumes after a restart: WSL ready ends the pending flag and marks the step done", () => {
    const waiting: WizardState = { ...setStep(FRESH_STATE, "wsl", "failed", "Restart Windows"), wsl_reboot_pending: true };
    const after = applyDetect(waiting, detect({ wsl: "ready", engine: NO_ENGINE, tools: tools(false) }));
    expect(after.wsl_reboot_pending).toBe(false);
    expect(after.steps.wsl?.status).toBe("done");
  });
  it("skips WSL off Windows and settles tools and engine that are already there", () => {
    const after = applyDetect(FRESH_STATE, detect({ os: "linux", wsl: "not_windows", tools: tools(true) }));
    expect(after.steps.wsl?.status).toBe("skipped");
    expect(after.steps.tools?.status).toBe("done");
    expect(after.steps.engine?.status).toBe("done");
  });
  it("says restart while pending and WSL is still off", () => {
    expect(wslView(WINDOWS_FRESH, FRESH_STATE)).toBe("enable");
    expect(wslView(WINDOWS_FRESH, { ...FRESH_STATE, wsl_reboot_pending: true })).toBe("restart");
    expect(wslView(detect({ wsl: "ready" }), FRESH_STATE)).toBe("ready");
    expect(wslView(detect({ os: "linux", wsl: "not_windows" }), FRESH_STATE)).toBe("not_applicable");
  });
});

async function open(f: Fake) {
  setOnboardingBridge(f);
  await act(async () => {
    await loadWizard();
  });
  return render(<WizardView />);
}
const click = async (name: RegExp | string) => {
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name }));
  });
};

describe("the wizard", () => {
  it("walks the steps on Windows: check, tools, WSL, PDK, project, done", async () => {
    const f = fake(WINDOWS_FRESH);
    await open(f);
    expect(screen.getByRole("heading", { name: "Check this computer" })).toBeTruthy();
    await click("Continue");
    expect(screen.getByRole("heading", { name: "Install the tools" })).toBeTruthy();
    await click(/Install tools/);
    expect(f.calls).toContain("toolsInstall");
    expect(f.disk.steps.tools?.status).toBe("done");
    // After the install the machine reports the tools; the next step is WSL.
    expect(await screen.findByRole("heading", { name: "WSL2, Linux on Windows" })).toBeTruthy();
    await click("Skip for now");
    expect(screen.queryByRole("heading", { name: "Add the engine" })).toBeNull();
    expect(await screen.findByRole("heading", { name: "Choose a PDK" })).toBeTruthy();
    expect(screen.getAllByText(/SkyWater 130 nm/).length).toBeGreaterThan(0);
    await click("Continue");
    expect(screen.getByRole("heading", { name: "Create a project" })).toBeTruthy();
    await click(/Create the sample project/);
    expect(newProjectStore.get()).toBe(true);
    expect(screen.getByRole("heading", { name: "All set" })).toBeTruthy();
    expect(screen.getByText(/Local assistant: set up later in the Assistant panel/)).toBeTruthy();
    await click("Finish");
    expect(f.disk.completed).toBe(true);
  });

  it("does not touch WSL until the button is pressed, then asks for a restart and resumes after it", async () => {
    const f = fake(WINDOWS_FRESH, { ...setStep(setStep(setStep(FRESH_STATE, "check", "done"), "tools", "done"), "engine", "skipped"), wsl_reboot_pending: false });
    await open(f);
    expect(screen.getByRole("heading", { name: "WSL2, Linux on Windows" })).toBeTruthy();
    expect(screen.getByText(/needs one restart of Windows/)).toBeTruthy();
    expect(f.calls).not.toContain("wslEnable");
    await click("Turn on WSL2");
    expect(f.calls.filter((c) => c === "wslEnable")).toHaveLength(1);
    expect(f.disk.wsl_reboot_pending).toBe(true);
    expect(screen.getByText(/Restart Windows to finish/)).toBeTruthy();

    // Windows restarted: a fresh app run loads the saved state and finds WSL on.
    cleanup();
    resetWizard();
    f.detectNow = detect({ wsl: "ready", tools: tools(true), engine: NO_ENGINE });
    await open(f);
    expect(f.disk.wsl_reboot_pending).toBe(false);
    expect(f.disk.steps.wsl?.status).toBe("done");
    expect(screen.queryByText(/Restart Windows to finish/)).toBeNull();
    expect(screen.getByRole("heading", { name: "Choose a PDK" })).toBeTruthy();
  });

  it("while the restart is pending and WSL is still off, 'check again' keeps the restart step", async () => {
    const f = fake(WINDOWS_FRESH, { ...setStep(FRESH_STATE, "wsl", "failed", "Restart"), wsl_reboot_pending: true });
    f.disk = { ...f.disk, steps: { ...f.disk.steps, check: { status: "done", message: null }, tools: { status: "done", message: null } } };
    await open(f);
    await click(/I restarted, check again/);
    expect(screen.getByText(/Restart Windows to finish/)).toBeTruthy();
    expect(f.disk.wsl_reboot_pending).toBe(true);
  });

  it("shows what to run when Windows needs an administrator, and keeps the step open", async () => {
    const f = fake(WINDOWS_FRESH, setStep(setStep(FRESH_STATE, "check", "done"), "tools", "done"));
    f.wslEnable = async () => ({ ok: false, needs_reboot: false, needs_admin: true, output: "requires elevation" });
    await open(f);
    await click("Turn on WSL2");
    expect(screen.getByText(/needs administrator rights/)).toBeTruthy();
    expect(screen.getByText(/wsl --install --no-distribution/)).toBeTruthy();
    expect(f.disk.steps.wsl?.status).toBe("failed");
    expect(f.disk.wsl_reboot_pending).toBe(false);
  });

  it("records a failed tools install, shows the message, and lets the user retry", async () => {
    const f = fake(WINDOWS_FRESH, setStep(FRESH_STATE, "check", "done"));
    f.fail["toolsInstall"] = "download failed: hash mismatch";
    await open(f);
    await click(/Install tools/);
    expect(screen.getByRole("alert").textContent).toMatch(/hash mismatch/);
    expect(f.disk.steps.tools?.status).toBe("failed");
    expect(screen.getByRole("heading", { name: "Install the tools" })).toBeTruthy();
    delete f.fail["toolsInstall"];
    await click(/Install tools/);
    expect(f.disk.steps.tools?.status).toBe("done");
  });

  it("shows progress while a step runs and Cancel stops it", async () => {
    const f = fake(WINDOWS_FRESH, setStep(FRESH_STATE, "check", "done"));
    f.hold["toolsInstall"] = () => undefined;
    await open(f);
    await click(/Install tools/);
    act(() => f.push({ step: "tools", text: "Downloading", done: 50, total: 100 }));
    const bar = screen.getByRole("progressbar");
    expect(bar.getAttribute("aria-valuenow")).toBe("50");
    expect(screen.getByText("Downloading")).toBeTruthy();
    // Nothing else can start meanwhile: the step list is disabled and the step's own buttons are gone.
    expect(screen.queryByRole("button", { name: "Skip for now" })).toBeNull();
    await click("Cancel");
    expect(f.calls).toContain("cancel");
    await act(async () => f.hold["toolsInstall"]?.());
  });

  it("one click sets up the engine and the Fab PDKs, then the card goes away", async () => {
    const f = fake(detect({ wsl: "ready", tools: tools(true), engine: NO_ENGINE }), setStep(FRESH_STATE, "check", "done"));
    await open(f);
    await waitFor(() => expect(screen.getByRole("option", { name: /F:/ })).toBeTruthy());
    const boxes = screen.getAllByRole("checkbox") as HTMLInputElement[];
    expect(boxes.length).toBeGreaterThan(0);
    // Untick everything but the first PDK.
    for (const b of boxes.slice(1)) if (b.checked) fireEvent.click(b);
    await click("Set up everything");
    const call = f.calls.find((c) => c.startsWith("setupEverything")) ?? "";
    expect(call.startsWith("setupEverything F:")).toBe(true);
    expect(call.split(" ")[2]?.split(",")).toHaveLength(1);
    expect(f.disk.steps.engine?.status).toBe("done");
    expect(f.disk.steps.pdk?.status).toBe("done");
    expect(screen.queryByRole("button", { name: "Set up everything" })).toBeNull();
  });

  it("PDKs already in the engine show as installed and are not set up again", async () => {
    const f = fake(detect({ wsl: "ready", tools: tools(true), engine: NO_ENGINE }), setStep(FRESH_STATE, "check", "done"));
    const all = parsePdks(fx["pdks"]);
    const [first] = all;
    f.pdkList = async () => all.map((p, i) => ({ ...p, installed: i === 0 }));
    await open(f);
    const box = () => screen.getByRole("checkbox", { name: new RegExp(first?.title ?? "") }) as HTMLInputElement;
    await waitFor(() => expect(box().disabled && box().checked).toBe(true));
    expect(box().parentElement?.textContent).toMatch(/installed/);
    await click("Set up everything");
    const call = f.calls.find((c) => c.startsWith("setupEverything")) ?? "";
    expect(call.split(" ")[2]?.split(",")).not.toContain(first?.name);
    expect(call.split(" ")[2]?.split(",").filter(Boolean)).toHaveLength(all.length - 1);
  });

  it("Learning PDKs are listed too, unticked until chosen", async () => {
    const f = fake(detect({ wsl: "ready", tools: tools(true), engine: NO_ENGINE }), setStep(FRESH_STATE, "check", "done"));
    const [fab] = parsePdks(fx["pdks"]);
    if (!fab) throw new Error("fixture has no PDK");
    const asap7 = { ...fab, name: "asap7", title: "ASAP7 (predictive 7 nm)", class_label: "Learning", installed: false };
    f.pdkList = async () => [{ ...fab, installed: false }, asap7];
    await open(f);
    const box = () => screen.getByRole("checkbox", { name: /ASAP7/ }) as HTMLInputElement;
    await waitFor(() => expect(box().checked).toBe(false));
    expect(box().parentElement?.textContent).toMatch(/Learning/);
    fireEvent.click(box());
    await click("Set up everything");
    const call = f.calls.find((c) => c.startsWith("setupEverything")) ?? "";
    expect(call.split(" ")[2]?.split(",")).toEqual([fab.name, "asap7"]);
  });

  it("after the engine is set up, the PDK step offers Learning PDKs with an Install button", async () => {
    const [fab] = parsePdks(fx["pdks"]);
    if (!fab) throw new Error("fixture has no PDK");
    const f = fake(detect({ wsl: "ready", tools: tools(true), engine: NO_ENGINE }), setStep(setStep(FRESH_STATE, "check", "done"), "engine", "done"));
    f.pdkList = async () => [{ ...fab, installed: true }, { ...fab, name: "asap7", title: "ASAP7 (predictive 7 nm)", class_label: "Learning", installed: false }];
    await open(f);
    await waitFor(() => expect(screen.getByRole("heading", { name: "Choose a PDK" })).toBeTruthy());
    expect(screen.queryByRole("button", { name: "Set up everything" })).toBeNull();
    expect(screen.getByText("ASAP7 (predictive 7 nm)").parentElement?.textContent).toMatch(/Learning/);
    await click(/Install asap7/);
    expect(f.calls).toContain("pdkInstall asap7");
  });

  it("one click needs WSL2 on first", async () => {
    const f = fake(detect({ wsl: "not_installed", tools: tools(true), engine: NO_ENGINE }), setStep(FRESH_STATE, "check", "done"));
    await open(f);
    expect((screen.getByRole("button", { name: "Set up everything" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("saves diagnostics with or without sources and shows where the zip is", async () => {
    const f = fake(WINDOWS_FRESH);
    await open(f);
    await click("Save diagnostics");
    expect(f.calls).toContain("diagnostics false");
    expect(screen.getByText(/d\.zip/)).toBeTruthy();
    fireEvent.click(screen.getByLabelText(/Include my project's source files/));
    await click("Save diagnostics");
    expect(f.calls).toContain("diagnostics true");
  });

  it("Continue on a step opened from the list moves on; nothing installed offers Skip", async () => {
    const f = fake(detect({ wsl: "ready", tools: tools(true), engine: NO_ENGINE }), setStep(FRESH_STATE, "check", "done"));
    const all = parsePdks(fx["pdks"]);
    f.pdkList = async () => all.map((p) => ({ ...p, installed: true }));
    await open(f);
    const nav = screen.getByRole("navigation", { name: "Setup steps" });
    await waitFor(() => expect(screen.getByRole("heading", { name: "Choose a PDK" })).toBeTruthy());
    // Tools are installed: Continue and Reinstall, no Skip.
    await act(async () => fireEvent.click(within(nav).getByRole("button", { name: /Install the tools/ })));
    expect(screen.getByRole("heading", { name: "Install the tools" })).toBeTruthy();
    expect(screen.getByRole("button", { name: /Reinstall tools/ })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Skip for now" })).toBeNull();
    await click("Continue");
    expect(screen.getByRole("heading", { name: "Choose a PDK" })).toBeTruthy();
    // Every PDK is installed: Continue only, and it moves on.
    expect(screen.queryByRole("button", { name: "Skip for now" })).toBeNull();
    await click("Continue");
    expect(screen.getByRole("heading", { name: "Create a project" })).toBeTruthy();
    await act(async () => fireEvent.click(within(nav).getByRole("button", { name: /Choose a PDK/ })));
    await click("Continue");
    expect(screen.getByRole("heading", { name: "Create a project" })).toBeTruthy();
  });

  it("Not now and Finish end the automatic opening and close the tab", async () => {
    const f = fake(WINDOWS_FRESH);
    await open(f);
    openWizard();
    await click("Not now");
    expect(f.disk.completed).toBe(true);
    expect(isTabOpen(WIZARD_TAB.id)).toBe(false);
    openWizard();
    await act(async () => finishWizard());
    expect(wizardStore.get().state.completed).toBe(true);
    expect(isTabOpen(WIZARD_TAB.id)).toBe(false);
  });

  it("has no accessibility violations in any step (axe in jsdom)", async () => {
    const f = fake(WINDOWS_FRESH);
    await open(f);
    const check = async (label: string) => {
      const r = await axe.run(document.body, { runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"] }, rules: { "color-contrast": { enabled: false } } });
      expect(r.violations.map((v) => `${label}: ${v.id} ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`)).toEqual([]);
    };
    await check("check");
    for (const name of ["Continue", "Skip for now", "Skip for now", "Continue"]) {
      await check(name);
      await click(name);
    }
    await check("done");
    const nav = screen.getByRole("navigation", { name: "Setup steps" });
    expect(within(nav).getAllByRole("listitem").length).toBeGreaterThan(5);
  });
});

describe("the bundle configuration", () => {
  const files = (): string[] => {
    const out: string[] = [];
    for (const b of [conf.bundle, overlay.bundle] as Record<string, unknown>[]) {
      for (const key of ["resources", "externalBin"]) {
        const v = b[key];
        if (Array.isArray(v)) out.push(...v.map(String));
        else if (v && typeof v === "object") out.push(...Object.keys(v), ...Object.values(v).map(String));
      }
    }
    return out;
  };
  it("ships the CLI and no model weights", () => {
    expect(files().some((p) => p.includes("indie"))).toBe(true);
    const weights = /\.(gguf|safetensors|onnx|pt|pth|ckpt|bin|npz)$|(^|[\\/])(models?|weights)([\\/]|$)/i;
    expect(files().filter((p) => weights.test(p))).toEqual([]);
  });
  it("does not carry the updater key or an endpoint in the committed config", () => {
    expect(JSON.stringify([conf, overlay])).not.toMatch(/pubkey|PRIVATE|endpoints/);
    expect((conf.bundle as Record<string, unknown>)["createUpdaterArtifacts"]).toBeUndefined();
  });
});

describe("wizard store", () => {
  it("is reset between tests", () => {
    vi.useRealTimers();
    expect(wizardStore.get().loaded).toBe(false);
    void waitFor;
  });
});
