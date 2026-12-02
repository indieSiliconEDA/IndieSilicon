// Settings validation, the settings page and the API key UI against a fake bridge (no Tauri,
// no Monaco, no keychain). `fixtures/settings.json` is written by the Rust test, so the
// parsers cannot drift from the backend.

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { resolveTheme, setThemePref, themeStore } from "../../core/theme.ts";
import type { DoctorReport } from "../../ipc/types.ts";
import { projectStore } from "../project/api.ts";
import { runsStore } from "../runs/api.ts";
import { PRESETS, applyAppearance, commandFor } from "./appearance.ts";
import { backendSettingsChanged, keyStore, loadSettings, resetSettingsState, saveSettings, settingsStore } from "./api.ts";
import { setSettingsBridge } from "./bridge.ts";
import type { SettingsBridge } from "./bridge.ts";
import { SettingsView } from "./SettingsView.tsx";
import { startSettings } from "./setup.ts";
import { DEFAULT_SETTINGS } from "./types.ts";
import type { KeyStatus, LoadedSettings, Settings } from "./types.ts";
import { normalizeSettings, parseKeyStatus, parseLoaded, validateSettings } from "./validate.ts";

// Monaco cannot run in jsdom: the lazily imported editor API is replaced by a recorder.
const monacoCalls: Array<Record<string, unknown>> = [];
vi.mock("monaco-editor/editor/editor.api", () => ({
  editor: {
    getEditors: () => [{ updateOptions: (o: Record<string, unknown>) => monacoCalls.push(o) }],
    onDidCreateEditor: () => ({ dispose: () => undefined }),
  },
}));

const fixtureModules = import.meta.glob("./fixtures/settings.json", { eager: true, import: "default" });
const fixture = fixtureModules["./fixtures/settings.json"] as { loaded: { settings: Record<string, unknown>; warnings: string[]; path: string }; key: unknown };

const withSettings = (over: Partial<Settings>): Settings => ({ ...DEFAULT_SETTINGS, ...over });

function report(wsl: string): DoctorReport {
  return {
    backends: [
      { label: "native", available: true },
      { label: `wsl:${wsl}`, available: true },
    ],
    tools: [{ name: "iverilog", purpose: "sim", stage: "simulation", phase: 0, found: true, backend: "native", version: "14.0" }],
  } as DoctorReport;
}

interface Fake extends SettingsBridge {
  disk: Settings;
  keyStored: string | null;
  keySets: string[];
}

function fakeBridge(initial: Partial<LoadedSettings> = {}): Fake {
  const f: Fake = {
    disk: initial.settings ?? DEFAULT_SETTINGS,
    keyStored: null,
    keySets: [],
    load: vi.fn(() => Promise.resolve({ settings: f.disk, warnings: initial.warnings ?? [], path: "C:/cfg/settings.json" })),
    save: vi.fn((s: Settings) => {
      f.disk = s;
      return Promise.resolve({ settings: s, warnings: [], path: "C:/cfg/settings.json" });
    }),
    wslDistros: vi.fn(() => Promise.resolve(["Ubuntu", "Debian"])),
    doctor: vi.fn(() => Promise.resolve(report(f.disk.wsl_distro || "Ubuntu"))),
    keyStatus: vi.fn((): Promise<KeyStatus> => Promise.resolve({ has_key: f.keyStored !== null, source: f.keyStored !== null ? "keychain" : null })),
    keySet: vi.fn((k: string) => {
      f.keySets.push(k);
      f.keyStored = k;
      return Promise.resolve<KeyStatus>({ has_key: true, source: "keychain" });
    }),
    keyClear: vi.fn(() => {
      f.keyStored = null;
      return Promise.resolve<KeyStatus>({ has_key: false, source: null });
    }),
  };
  return f;
}

beforeEach(() => {
  resetSettingsState();
  monacoCalls.length = 0;
  projectStore.set({ info: null, tree: [], loading: false, error: null });
});

afterEach(() => {
  cleanup();
  document.documentElement.removeAttribute("style");
});

describe("validation", () => {
  it("accepts the defaults", () => {
    expect(validateSettings(DEFAULT_SETTINGS)).toEqual({});
  });

  it("rejects each invalid field with its own message", () => {
    const errors = validateSettings(
      withSettings({
        editor_font_size: 4,
        editor_font_family: "Fira; drop",
        wsl_distro: "-d evil",
        docker_image: "has space",
        agent_model: "claude opus",
        keybinding_preset: "emacs" as never,
        theme: "blue" as never,
      }),
    );
    expect(Object.keys(errors).sort()).toEqual(["agent_model", "docker_image", "editor_font_family", "editor_font_size", "keybinding_preset", "theme", "wsl_distro"]);
    expect(validateSettings(withSettings({ editor_font_size: 41 })).editor_font_size).toMatch(/8 to 40/);
    expect(validateSettings(withSettings({ editor_font_size: 12.5 })).editor_font_size).toBeDefined();
    expect(validateSettings(withSettings({ editor_font_size: Number.NaN })).editor_font_size).toBeDefined();
  });

  it("accepts realistic overrides", () => {
    const ok = withSettings({
      theme: "light",
      editor_font_size: 16,
      wsl_distro: "Ubuntu-22.04",
      docker_image: "ghcr.io/indiesilicon/engine:1.2@sha256:abc",
      agent_model: "claude-sonnet-5-5",
      tool_path_extras: ["C:\\oss-cad-suite\\bin", "/opt/tools"],
    });
    expect(validateSettings(ok)).toEqual({});
  });

  it("normalises like the backend: trims and drops blank or repeated directories", () => {
    const n = normalizeSettings(withSettings({ wsl_distro: " Ubuntu ", tool_path_extras: [" C:/a ", "", "C:/a", "D:/b"] }));
    expect(n.wsl_distro).toBe("Ubuntu");
    expect(n.tool_path_extras).toEqual(["C:/a", "D:/b"]);
  });

  it("knows which changes need the toolchain re-detected", () => {
    expect(backendSettingsChanged(DEFAULT_SETTINGS, withSettings({ wsl_distro: "Debian" }))).toBe(true);
    expect(backendSettingsChanged(DEFAULT_SETTINGS, withSettings({ docker_image: "x:1" }))).toBe(true);
    expect(backendSettingsChanged(DEFAULT_SETTINGS, withSettings({ tool_path_extras: ["/x"] }))).toBe(true);
    expect(backendSettingsChanged(DEFAULT_SETTINGS, withSettings({ theme: "dark", editor_font_size: 15 }))).toBe(false);
  });
});

describe("what Rust sends", () => {
  it("parses the Rust-written fixture", () => {
    const loaded = parseLoaded(fixture.loaded);
    expect(loaded.settings).toEqual(DEFAULT_SETTINGS);
    expect(loaded.warnings).toHaveLength(1);
    expect(parseKeyStatus(fixture.key)).toEqual({ has_key: true, source: "keychain" });
  });

  it("fails loudly on drift", () => {
    expect(() => parseLoaded({ ...fixture.loaded, settings: { ...fixture.loaded.settings, theme: "blue" } })).toThrow(/theme/);
    expect(() => parseLoaded({ ...fixture.loaded, settings: { ...fixture.loaded.settings, tool_path_extras: "x" } })).toThrow(/tool_path_extras/);
    expect(() => parseKeyStatus({ has_key: "yes" })).toThrow(/has_key/);
    expect(() => parseKeyStatus({ has_key: true, source: "disk" })).toThrow(/source/);
  });
});

describe("settings store", () => {
  it("loads, then saves a valid change through the bridge", async () => {
    const bridge = fakeBridge({ settings: withSettings({ theme: "dark" }) });
    setSettingsBridge(bridge);
    await loadSettings();
    expect(settingsStore.get().settings.theme).toBe("dark");
    expect(await saveSettings(withSettings({ theme: "light", wsl_distro: " Debian " }))).toBe(true);
    expect(bridge.save).toHaveBeenCalledWith(expect.objectContaining({ theme: "light", wsl_distro: "Debian" }));
    expect(settingsStore.get().savedCount).toBe(1);
  });

  it("refuses an invalid save without calling the backend", async () => {
    const bridge = fakeBridge();
    setSettingsBridge(bridge);
    expect(await saveSettings(withSettings({ editor_font_size: 99 }))).toBe(false);
    expect(bridge.save).not.toHaveBeenCalled();
    expect(settingsStore.get().error).toMatch(/8 to 40/);
  });

  it("keeps running on the defaults when loading fails, and says why", async () => {
    setSettingsBridge({ ...fakeBridge(), load: () => Promise.reject(new Error("disk on fire")) });
    await loadSettings();
    expect(settingsStore.get().settings).toEqual(DEFAULT_SETTINGS);
    expect(settingsStore.get().loaded).toBe(true);
    expect(settingsStore.get().error).toMatch(/disk on fire/);
  });
});

describe("settings page", () => {
  async function open(bridge = fakeBridge()) {
    setSettingsBridge(bridge);
    await loadSettings();
    render(<SettingsView />);
    await waitFor(() => expect(screen.getByTestId("doctor-backends")).toBeTruthy());
    return bridge;
  }

  it("shows what the file had wrong", async () => {
    await open(fakeBridge({ warnings: ["editor_font_size: out of range; using the default"] }));
    expect(screen.getByText(/were invalid and were reset/)).toBeTruthy();
    expect(screen.getByText(/editor_font_size: out of range/)).toBeTruthy();
  });

  it("blocks Save and shows the error for an invalid font size, allows a valid one", async () => {
    const bridge = await open();
    const save = screen.getByRole("button", { name: "Save" }) as HTMLButtonElement;
    expect(save.disabled).toBe(true); // nothing changed yet

    const size = screen.getByLabelText("Editor font size");
    fireEvent.change(size, { target: { value: "99" } });
    expect(screen.getByRole("alert").textContent).toMatch(/8 to 40/);
    expect(save.disabled).toBe(true);

    fireEvent.change(size, { target: { value: "16" } });
    expect(screen.queryByRole("alert")).toBeNull();
    expect(save.disabled).toBe(false);
    fireEvent.click(save);
    await waitFor(() => expect(bridge.save).toHaveBeenCalled());
    expect(bridge.disk.editor_font_size).toBe(16);
  });

  it("saves the WSL distro, theme, image, model and tool directories", async () => {
    const bridge = await open();
    fireEvent.change(screen.getByLabelText("Theme"), { target: { value: "light" } });
    fireEvent.change(screen.getByLabelText("WSL distro"), { target: { value: "Debian" } });
    fireEvent.change(screen.getByLabelText("Docker image"), { target: { value: "eng:2" } });
    fireEvent.change(screen.getByLabelText("Model"), { target: { value: "claude-opus-5-5" } });
    fireEvent.change(screen.getByLabelText("Extra tool directories"), { target: { value: "C:/a\n\nC:/b" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(bridge.save).toHaveBeenCalled());
    expect(bridge.disk).toMatchObject({ theme: "light", wsl_distro: "Debian", docker_image: "eng:2", agent_model: "claude-opus-5-5", tool_path_extras: ["C:/a", "C:/b"] });
  });

  it("flags a bad distro name and offers the installed ones", async () => {
    await open();
    fireEvent.change(screen.getByLabelText("WSL distro"), { target: { value: "-e sh" } });
    expect(screen.getByRole("alert").textContent).toMatch(/distro name/);
    expect(document.querySelectorAll("datalist option")).toHaveLength(2);
  });

  it("Revert restores the saved values", async () => {
    await open();
    const font = screen.getByLabelText("Editor font") as HTMLInputElement;
    fireEvent.change(font, { target: { value: "Consolas" } });
    fireEvent.click(screen.getByRole("button", { name: "Revert" }));
    expect(font.value).toBe(DEFAULT_SETTINGS.editor_font_family);
  });

  it("changing the WSL distro changes the backend the Doctor section reports", async () => {
    await open();
    expect(screen.getByTestId("doctor-backends").textContent).toContain("wsl:Ubuntu");
    fireEvent.change(screen.getByLabelText("WSL distro"), { target: { value: "Debian" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.getByTestId("doctor-backends").textContent).toContain("wsl:Debian"));
    expect(screen.getByTestId("doctor-backends").textContent).not.toContain("wsl:Ubuntu");
  });

  it("Re-check probes again and passes the open project", async () => {
    projectStore.set({ info: { name: "p", root: "C:/proj", top: "t", backends: [] }, tree: [], loading: false, error: null });
    const bridge = await open();
    expect(bridge.doctor).toHaveBeenLastCalledWith("C:/proj");
    const before = (bridge.doctor as ReturnType<typeof vi.fn>).mock.calls.length;
    fireEvent.click(screen.getByRole("button", { name: "Re-check" }));
    await waitFor(() => expect((bridge.doctor as ReturnType<typeof vi.fn>).mock.calls.length).toBe(before + 1));
  });
});

describe("API key", () => {
  const SECRET = "sk-ant-api03-SECRET-VALUE";

  async function open(bridge = fakeBridge()) {
    setSettingsBridge(bridge);
    await loadSettings();
    render(<SettingsView />);
    await waitFor(() => expect(screen.getByTestId("key-status").textContent).not.toBe("Checking..."));
    return bridge;
  }

  it("starts without a key, saves one, never shows it again, and clears it", async () => {
    const bridge = await open();
    expect(screen.getByTestId("key-status").textContent).toBe("No key is configured.");
    const clear = screen.getByRole("button", { name: "Clear key" }) as HTMLButtonElement;
    expect(clear.disabled).toBe(true);

    const input = screen.getByLabelText("API key") as HTMLInputElement;
    expect(input.type).toBe("password");
    const save = screen.getByRole("button", { name: "Save key" }) as HTMLButtonElement;
    expect(save.disabled).toBe(true);
    fireEvent.change(input, { target: { value: SECRET } });
    fireEvent.click(save);

    await waitFor(() => expect(screen.getByTestId("key-status").textContent).toMatch(/stored in your OS keychain/));
    expect(bridge.keySets).toEqual([SECRET]);
    // The field is emptied and the key is nowhere in the page.
    expect(input.value).toBe("");
    expect(document.body.innerHTML).not.toContain("SECRET-VALUE");
    expect(JSON.stringify(keyStore.get())).not.toContain("SECRET-VALUE");
    expect(screen.getByRole("status").textContent).toMatch(/saved/);

    fireEvent.click(screen.getByRole("button", { name: "Clear key" }));
    await waitFor(() => expect(screen.getByTestId("key-status").textContent).toBe("No key is configured."));
    expect(bridge.keyClear).toHaveBeenCalled();
  });

  it("reports an environment key and explains that clearing leaves it", async () => {
    const bridge = fakeBridge();
    bridge.keyStatus = vi.fn(() => Promise.resolve<KeyStatus>({ has_key: true, source: "environment" }));
    await open(bridge);
    expect(screen.getByTestId("key-status").textContent).toMatch(/ANTHROPIC_API_KEY/);
    expect((screen.getByRole("button", { name: "Clear key" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("shows a keychain failure without the key", async () => {
    const bridge = fakeBridge();
    bridge.keySet = vi.fn(() => Promise.reject(new Error("OS keychain: access denied")));
    await open(bridge);
    fireEvent.change(screen.getByLabelText("API key"), { target: { value: SECRET } });
    fireEvent.click(screen.getByRole("button", { name: "Save key" }));
    await waitFor(() => expect(screen.getByRole("status").textContent).toMatch(/access denied/));
    // The typed text stays in the field so the person can retry, but nothing else echoes it.
    expect(screen.getByRole("status").textContent).not.toContain("SECRET-VALUE");
    expect(screen.getByTestId("key-status").textContent).not.toContain("SECRET-VALUE");
    expect(JSON.stringify(keyStore.get())).not.toContain("SECRET-VALUE");
  });

  it("tells the AI panel to re-check after a change", async () => {
    const bridge = fakeBridge();
    setSettingsBridge(bridge);
    const keyChanged = vi.fn();
    const stop = startSettings({ keyChanged });
    render(<SettingsView />);
    await waitFor(() => expect(screen.getByTestId("key-status").textContent).not.toBe("Checking..."));
    fireEvent.change(screen.getByLabelText("API key"), { target: { value: SECRET } });
    fireEvent.click(screen.getByRole("button", { name: "Save key" }));
    await waitFor(() => expect(keyChanged).toHaveBeenCalledTimes(1));
    stop();
  });
});

describe("applying settings", () => {
  it("resolves the system theme from the OS and explicit themes as they are", () => {
    expect(resolveTheme("light")).toBe("light");
    expect(resolveTheme("dark")).toBe("dark");
    expect(["light", "dark"]).toContain(resolveTheme("system"));
  });

  it("sets the theme, the font variables and the Monaco options", async () => {
    applyAppearance(withSettings({ theme: "light", editor_font_size: 18, editor_font_family: "Consolas" }));
    expect(themeStore.get()).toBe("light");
    expect(document.documentElement.style.getPropertyValue("--editor-font-size")).toBe("18px");
    expect(document.documentElement.style.getPropertyValue("--editor-font-family")).toBe("Consolas");
    await waitFor(() => expect(monacoCalls).toContainEqual({ fontFamily: "Consolas", fontSize: 18 }));
  });

  it("re-opens the project when a backend setting changes, but not for fonts or during a run", async () => {
    const bridge = fakeBridge();
    setSettingsBridge(bridge);
    const root = "C:/proj";
    const info = { name: "p", root, top: "t", backends: [] };
    const opened = vi.fn(() => Promise.resolve(info));
    const { setApi } = await import("../../ipc/index.ts");
    setApi({ openProject: opened, projectTree: () => Promise.resolve([]) } as never);
    projectStore.set({ info, tree: [], loading: false, error: null });

    const stop = startSettings({ keyChanged: () => undefined });
    await waitFor(() => expect(settingsStore.get().loaded).toBe(true));
    await act(async () => {
      await saveSettings(withSettings({ editor_font_size: 15 }));
    });
    expect(opened).not.toHaveBeenCalled();

    await act(async () => {
      await saveSettings(withSettings({ editor_font_size: 15, wsl_distro: "Debian" }));
    });
    await waitFor(() => expect(opened).toHaveBeenCalledWith(root));

    runsStore.set((s) => ({ ...s, current: { runId: "r1", op: "sim", cancelling: false } }));
    await act(async () => {
      await saveSettings(withSettings({ editor_font_size: 15, wsl_distro: "Ubuntu" }));
    });
    expect(opened).toHaveBeenCalledTimes(1);
    runsStore.set((s) => ({ ...s, current: null }));
    stop();
  });

  it("saves the theme when it is toggled elsewhere", async () => {
    const bridge = fakeBridge({ settings: withSettings({ theme: "dark" }) });
    setSettingsBridge(bridge);
    const stop = startSettings({ keyChanged: () => undefined });
    await waitFor(() => expect(settingsStore.get().loaded).toBe(true));
    await waitFor(() => expect(themeStore.get()).toBe("dark"));
    expect(bridge.save).not.toHaveBeenCalled(); // applying the loaded theme is not a change
    act(() => setThemePref("light"));
    await waitFor(() => expect(bridge.save).toHaveBeenCalledWith(expect.objectContaining({ theme: "light" })));
    stop();
  });

  it("saves `system` when it is picked elsewhere, even if it resolves to the same mode", async () => {
    const bridge = fakeBridge({ settings: withSettings({ theme: "dark" }) });
    setSettingsBridge(bridge);
    const stop = startSettings({ keyChanged: () => undefined });
    await waitFor(() => expect(settingsStore.get().loaded).toBe(true));
    act(() => setThemePref("system"));
    await waitFor(() => expect(bridge.save).toHaveBeenCalledWith(expect.objectContaining({ theme: "system" })));
    stop();
  });
});

describe("keyboard shortcuts", () => {
  const key = (over: Partial<KeyboardEvent>) => ({ key: "", ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, ...over });

  it("the VS Code preset maps Ctrl+` and friends", () => {
    expect(commandFor("vscode", key({ key: "`", ctrlKey: true }))).toBe("terminal.toggle");
    expect(commandFor("vscode", key({ key: "~", ctrlKey: true, shiftKey: true }))).toBe("terminal.new");
    expect(commandFor("vscode", key({ key: ",", metaKey: true }))).toBe("settings.open");
    expect(commandFor("vscode", key({ key: "`" }))).toBeNull();
    expect(commandFor("vscode", key({ key: "`", ctrlKey: true, altKey: true }))).toBeNull();
  });

  it("the none preset binds nothing", () => {
    expect(PRESETS.none).toEqual([]);
    expect(commandFor("none", key({ key: "`", ctrlKey: true }))).toBeNull();
  });

  it("every bound command is documented in the page", async () => {
    setSettingsBridge(fakeBridge());
    render(<SettingsView />);
    const list = screen.getByText(/toggles the terminal/).closest("ul")!;
    expect(within(list).getAllByRole("listitem")).toHaveLength(PRESETS.vscode.length);
  });
});
