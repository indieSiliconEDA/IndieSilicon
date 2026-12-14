import { afterEach, describe, expect, it, vi } from "vitest";

import { baseName, normalizePath, pathKey, relativeTo, resolveAgainst } from "./paths.ts";
import { contributions, registerFeature, resetRegistry, runCommand } from "./registry.ts";
import { createStore } from "./store.ts";
import { activateTab, closeTab, onTabClosed, openTab, setTabDirty, tabsStore } from "./tabs.ts";

describe("paths", () => {
  it("normalises Windows paths, verbatim prefixes and trailing slashes", () => {
    expect(normalizePath("C:\\proj\\rtl\\a.v")).toBe("C:/proj/rtl/a.v");
    expect(normalizePath("\\\\?\\C:\\proj")).toBe("C:/proj");
    expect(normalizePath("/home/me/proj/")).toBe("/home/me/proj");
    // A project on a WSL distro's disk: what canonicalize returns (`\\?\UNC\...`) is the UNC path, not a relative one.
    expect(normalizePath("\\\\?\\UNC\\wsl.localhost\\engine\\home\\me\\p")).toBe("//wsl.localhost/engine/home/me/p");
    expect(normalizePath("\\\\wsl.localhost\\engine\\home\\me\\p\\")).toBe("//wsl.localhost/engine/home/me/p");
    const unc = "\\\\?\\UNC\\wsl.localhost\\engine\\home\\me\\p";
    expect(resolveAgainst(unc, "rtl/a.v")).toBe("//wsl.localhost/engine/home/me/p/rtl/a.v");
    expect(resolveAgainst(unc, `${unc}\\rtl\\a.v`)).toBe("//wsl.localhost/engine/home/me/p/rtl/a.v");
    expect(relativeTo(unc, `${unc}\\rtl\\a.v`)).toBe("rtl/a.v");
  });

  it("compares Windows paths case-insensitively but POSIX paths exactly", () => {
    expect(pathKey("C:\\Proj\\A.v")).toBe(pathKey("c:/proj/a.v"));
    expect(pathKey("/home/Me/a.v")).not.toBe(pathKey("/home/me/a.v"));
  });

  it("resolves relative diagnostics against the project root", () => {
    expect(resolveAgainst("C:\\proj", "rtl/counter.v")).toBe("C:/proj/rtl/counter.v");
    expect(resolveAgainst("C:/proj", "./rtl/counter.v")).toBe("C:/proj/rtl/counter.v");
    expect(resolveAgainst("C:/proj", "D:\\other\\x.v")).toBe("D:/other/x.v");
    expect(resolveAgainst("/p", "/abs/x.v")).toBe("/abs/x.v");
  });

  it("shows paths relative to the root when inside it", () => {
    expect(relativeTo("C:/Proj", "c:\\proj\\rtl\\a.v")).toBe("rtl/a.v");
    expect(relativeTo("C:/proj", "D:/x/a.v")).toBe("D:/x/a.v");
    expect(baseName("C:\\proj\\rtl\\a.v")).toBe("a.v");
  });
});

describe("store", () => {
  it("notifies on change only", () => {
    const s = createStore({ n: 0 });
    const fn = vi.fn();
    const off = s.subscribe(fn);
    s.set((x) => ({ n: x.n + 1 }));
    s.set(s.get());
    expect(fn).toHaveBeenCalledTimes(1);
    off();
    s.set({ n: 5 });
    expect(fn).toHaveBeenCalledTimes(1);
  });
});

describe("feature registry", () => {
  afterEach(resetRegistry);
  const Stub = () => null;

  it("collects contributions from all features, sorted by order", () => {
    registerFeature({ id: "a", bottomPanels: [{ id: "a.p", label: "A", order: 30, component: Stub }] });
    registerFeature({
      id: "b",
      bottomPanels: [{ id: "b.p", label: "B", order: 10, component: Stub }],
      toolbar: [{ id: "b.t", label: "T", run: () => undefined }],
    });
    expect(contributions.bottomPanels().map((p) => p.id)).toEqual(["b.p", "a.p"]);
    expect(contributions.toolbar()).toHaveLength(1);
  });

  it("re-registering the same feature id replaces it (hot reload)", () => {
    registerFeature({ id: "a", commands: [{ id: "a.x", title: "one", run: () => undefined }] });
    registerFeature({ id: "a", commands: [{ id: "a.x", title: "two", run: () => undefined }] });
    expect(contributions.commands().map((c) => c.title)).toEqual(["two"]);
  });

  it("rejects an id that two features both contribute", () => {
    registerFeature({ id: "a", commands: [{ id: "x", title: "x", run: () => undefined }] });
    expect(() => registerFeature({ id: "b", commands: [{ id: "x", title: "x", run: () => undefined }] })).toThrow(/both contribute/);
  });

  it("rejects duplicate ids inside one feature", () => {
    expect(() =>
      registerFeature({
        id: "a",
        tabViews: [
          { kind: "k", component: Stub },
          { kind: "k", component: Stub },
        ],
      }),
    ).toThrow(/duplicate/);
  });

  it("runs init once and its cleanup on replacement", () => {
    const cleanup = vi.fn();
    const init = vi.fn(() => cleanup);
    registerFeature({ id: "a", init });
    expect(init).toHaveBeenCalledTimes(1);
    registerFeature({ id: "a" });
    expect(cleanup).toHaveBeenCalledTimes(1);
  });

  it("runs commands by id", async () => {
    const run = vi.fn();
    registerFeature({ id: "a", commands: [{ id: "a.go", title: "go", run }] });
    await runCommand("a.go");
    expect(run).toHaveBeenCalled();
    expect(() => runCommand("nope")).toThrow(/unknown command/);
  });
});

describe("tabs", () => {
  afterEach(() => tabsStore.set({ tabs: [], activeId: null, dirty: {} }));

  it("opens, activates, tracks dirty and picks a neighbour on close", () => {
    const closed = vi.fn();
    const off = onTabClosed(closed);
    openTab({ id: "a", kind: "k", title: "A" });
    openTab({ id: "b", kind: "k", title: "B" });
    openTab({ id: "c", kind: "k", title: "C" });
    activateTab("b");
    setTabDirty("b", true);
    expect(tabsStore.get().dirty).toEqual({ b: true });
    closeTab("b");
    expect(tabsStore.get().tabs.map((t) => t.id)).toEqual(["a", "c"]);
    expect(tabsStore.get().activeId).toBe("c");
    expect(tabsStore.get().dirty).toEqual({});
    expect(closed).toHaveBeenCalledWith(expect.objectContaining({ id: "b" }));
    off();
  });

  it("opening an open tab activates it instead of duplicating", () => {
    openTab({ id: "a", kind: "k", title: "A" });
    openTab({ id: "b", kind: "k", title: "B" });
    openTab({ id: "a", kind: "k", title: "A2" });
    expect(tabsStore.get().tabs).toHaveLength(2);
    expect(tabsStore.get().activeId).toBe("a");
    expect(tabsStore.get().tabs[0]?.title).toBe("A2");
  });
});
