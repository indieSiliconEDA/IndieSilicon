import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// A controllable prefers-color-scheme: light query.
let osLight = false;
let listeners: Array<() => void> = [];
function mockMatchMedia() {
  window.matchMedia = ((query: string) => ({
    get matches() {
      return query.includes("light") && osLight;
    },
    media: query,
    addEventListener: (_: string, l: () => void) => void listeners.push(l),
    removeEventListener: () => undefined,
  })) as unknown as typeof window.matchMedia;
}
const flipOs = (light: boolean) => {
  osLight = light;
  for (const l of listeners) l();
};

async function load() {
  vi.resetModules();
  return import("./theme.ts");
}

beforeEach(() => {
  localStorage.clear();
  osLight = false;
  listeners = [];
  mockMatchMedia();
  delete document.documentElement.dataset["theme"];
});
afterEach(() => localStorage.clear());

describe("theme", () => {
  it("defaults to the system setting and resolves it from the OS", async () => {
    osLight = true;
    const t = await load();
    expect(t.themePrefStore.get()).toBe("system");
    expect(t.themeStore.get()).toBe("light");
  });

  it("restores a stored value, and falls back to system for an unknown one", async () => {
    localStorage.setItem("indie.theme.v1", "light");
    let t = await load();
    expect([t.themePrefStore.get(), t.themeStore.get()]).toEqual(["light", "light"]);
    localStorage.setItem("indie.theme.v1", "sepia");
    t = await load();
    expect([t.themePrefStore.get(), t.themeStore.get()]).toEqual(["system", "dark"]);
  });

  it("applies data-theme and color-scheme to <html> and persists the choice", async () => {
    const t = await load();
    t.initTheme();
    expect(document.documentElement.dataset["theme"]).toBe("dark");
    t.setThemePref("light");
    expect(document.documentElement.dataset["theme"]).toBe("light");
    expect(document.documentElement.style.colorScheme).toBe("light");
    expect(localStorage.getItem("indie.theme.v1")).toBe("light");
    t.setThemePref("system");
    expect(localStorage.getItem("indie.theme.v1")).toBe("system");
    expect(document.documentElement.dataset["theme"]).toBe("dark");
  });

  it("follows the OS live in system mode only", async () => {
    const t = await load();
    t.initTheme();
    flipOs(true);
    expect(document.documentElement.dataset["theme"]).toBe("light");
    t.setThemePref("dark");
    flipOs(false);
    flipOs(true);
    expect(document.documentElement.dataset["theme"]).toBe("dark");
  });

  it("toggles between the two resolved modes", async () => {
    const t = await load();
    t.toggleTheme();
    expect([t.themePrefStore.get(), t.themeStore.get()]).toEqual(["light", "light"]);
    t.toggleTheme();
    expect(t.themeStore.get()).toBe("dark");
  });

  it("works without matchMedia", async () => {
    // @ts-expect-error simulating a webview without it
    delete window.matchMedia;
    const t = await load();
    expect(() => t.initTheme()).not.toThrow();
    expect(t.themeStore.get()).toBe("dark");
  });

  it("the pre-paint script agrees with the store for every stored value", async () => {
    const { readFileSync } = await import("node:fs");
    const code = readFileSync("public/theme-init.js", "utf8");
    for (const [stored, os, want] of [["light", false, "light"], ["dark", true, "dark"], [null, true, "light"], [null, false, "dark"], ["junk", true, "light"]] as const) {
      localStorage.clear();
      if (stored) localStorage.setItem("indie.theme.v1", stored);
      osLight = os;
      delete document.documentElement.dataset["theme"];
      new Function(code)();
      expect(document.documentElement.dataset["theme"]).toBe(want);
    }
  });
});
