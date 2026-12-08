// The schematic viewer against a fake bridge and the real netlistsvg/elkjs on real Yosys netlists:
// generating, drawing, clicking a cell (opens the source), search, drill-down, the size guard,
// failures, cancelling, the editor line highlight and the editor hooks (with a fake Monaco).
// What jsdom cannot show (layout in a browser, panning with a mouse) is on the manual list in
// docs/status/5C-schematic.md.

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { tabsStore } from "../../core/tabs.ts";
import { setApi } from "../../ipc/index.ts";
import type { IndieApi, RunRecord } from "../../ipc/index.ts";
import { resetEditorState, revealStore } from "../editor/api.ts";
import { projectStore } from "../project/api.ts";
import { OutputPanel } from "../runs/RunsUi.tsx";
import { runsStore } from "../runs/api.ts";
import {
  SCHEMATIC_TAB_ID,
  cancelSchematic,
  currentModuleName,
  generateSchematic,
  highlightEditorLine,
  openSchematic,
  resetSchematic,
  schematicStore,
  showInSchematic,
} from "./api.ts";
import { setSchematicBridge } from "./bridge.ts";
import type { SchematicBridge } from "./bridge.ts";
import { SchematicTab } from "./SchematicTab.tsx";
import { counterData, wrapData } from "./testData.ts";
import type { Generated, SchematicData } from "./types.ts";

// ---- a fake Monaco, just enough for editorSync ------------------------------------------

interface FakeEditor {
  path: string | null;
  cursorListeners: Array<(e: { position: { lineNumber: number } }) => void>;
  actions: Array<{ id: string; label: string; run: (ed: unknown) => void }>;
  position: { lineNumber: number };
}

const editors: FakeEditor[] = [];
const createListeners: Array<(ed: unknown) => void> = [];

function makeEditor(path: string | null, line = 1): FakeEditor {
  const ed: FakeEditor = { path, cursorListeners: [], actions: [], position: { lineNumber: line } };
  return Object.assign(ed, {
    getModel: () => (ed.path ? { uri: { scheme: "file", fsPath: ed.path } } : null),
    getPosition: () => ed.position,
    hasTextFocus: () => true,
    addAction: (a: FakeEditor["actions"][number]) => {
      ed.actions.push(a);
      return { dispose: () => ed.actions.splice(ed.actions.indexOf(a), 1) };
    },
    onDidChangeCursorPosition: (cb: FakeEditor["cursorListeners"][number]) => {
      ed.cursorListeners.push(cb);
      return { dispose: () => ed.cursorListeners.splice(ed.cursorListeners.indexOf(cb), 1) };
    },
  });
}

vi.mock("monaco-editor/editor/editor.api", () => ({
  editor: {
    getEditors: () => editors,
    onDidCreateEditor: (cb: (ed: unknown) => void) => {
      createListeners.push(cb);
      return { dispose: () => createListeners.splice(createListeners.indexOf(cb), 1) };
    },
  },
}));

// ---- setup ------------------------------------------------------------------------------

// jsdom has no PointerEvent; without one, Testing Library builds a plain Event that carries no
// button or coordinates.
if (!("PointerEvent" in window)) {
  class PointerEventShim extends MouseEvent {
    pointerId: number;
    constructor(type: string, init: PointerEventInit = {}) {
      super(type, init);
      this.pointerId = init.pointerId ?? 1;
    }
  }
  Object.defineProperty(window, "PointerEvent", { value: PointerEventShim, configurable: true });
}

const ROOT = "/proj";

function record(over: Partial<RunRecord> = {}): RunRecord {
  return {
    op: "schematic",
    ok: true,
    summary: "1 module(s), 4 cell(s)",
    run_dir: `${ROOT}/runs/schematic/20261127-100000`,
    started: "2026-11-27T10:00:00+00:00",
    duration_ms: 60,
    commands: [],
    diagnostics: [],
    metrics: {},
    artifacts: [],
    ...over,
  };
}

function fakeBridge(data: SchematicData = counterData()) {
  const b = {
    generate: vi.fn((): Promise<Generated> => Promise.resolve({ record: record(), data })),
    cancel: vi.fn(() => Promise.resolve(true)),
  };
  return b satisfies SchematicBridge;
}

function fakeApi(): IndieApi {
  const unlisten = () => Promise.resolve(() => undefined);
  return {
    openProject: vi.fn(),
    newProject: vi.fn(),
    listTemplates: vi.fn(),
    projectTree: vi.fn(() => Promise.resolve([])),
    readFile: vi.fn(() => Promise.resolve("module counter;\nendmodule\n")),
    writeFile: vi.fn(() => Promise.resolve()),
    createEntry: vi.fn(() => Promise.resolve()),
    renameEntry: vi.fn(() => Promise.resolve()),
    deleteEntry: vi.fn(() => Promise.resolve()),
    setTopModule: vi.fn(() => Promise.reject(new Error("not in this test"))),
    missingTops: vi.fn(() => Promise.resolve([])),
    runOp: vi.fn(),
    cancelOp: vi.fn(() => Promise.resolve(true)),
    doctor: vi.fn(),
    recentProjects: vi.fn(),
    recentAdd: vi.fn(),
    recentRemove: vi.fn(),
    projectSummary: vi.fn(),
    onRunEvent: vi.fn(unlisten),
    onRunFinished: vi.fn(unlisten),
    pickDirectory: vi.fn(),
  } as IndieApi;
}

let bridge: ReturnType<typeof fakeBridge>;
let previous: SchematicBridge;
let api: IndieApi;

beforeEach(() => {
  api = fakeApi();
  setApi(api);
  bridge = fakeBridge();
  previous = setSchematicBridge(bridge);
  projectStore.set({ info: { name: "counter", root: ROOT, top: "counter", backends: [] }, tree: [], loading: false, error: null });
  runsStore.set({ current: null, lines: [], dropped: 0, latest: {}, last: null });
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
  resetEditorState();
  resetSchematic();
  editors.length = 0;
  createListeners.length = 0;
});

afterEach(() => {
  cleanup();
  setSchematicBridge(previous);
  vi.useRealTimers();
});

const cellEl = (container: HTMLElement, name: string) => container.querySelector(`g[id="cell_${name}"]`) as SVGGElement | null;

/** Renders the tab and waits until the drawing is mounted. */
async function openAndDraw() {
  const view = render(<SchematicTab />);
  await act(async () => {
    await openSchematic();
  });
  await waitFor(() => expect(view.container.querySelector(".sch__stage svg")).not.toBeNull(), { timeout: 20000 });
  return view;
}

// As in a browser: the viewport captures the pointer, so pointer-up targets the viewport, not the cell.
function click(el: Element) {
  fireEvent.pointerDown(el, { button: 0, clientX: 10, clientY: 10 });
  fireEvent.pointerUp(screen.getByTestId("schematic-viewport"), { button: 0, clientX: 10, clientY: 10 });
}

// ---- the store --------------------------------------------------------------------------

describe("generating", () => {
  it("opens the tab, saves, runs the pass for the project root and shows the top module", async () => {
    await openSchematic();
    expect(bridge.generate).toHaveBeenCalledTimes(1);
    expect((bridge.generate.mock.calls as unknown as Array<[{ root: string }]>)[0]![0]).toMatchObject({ root: ROOT });
    expect(tabsStore.get().tabs.map((t) => t.id)).toEqual([SCHEMATIC_TAB_ID]);
    const s = schematicStore.get();
    expect(s.status).toBe("ready");
    expect(currentModuleName(s)).toBe("counter");
  });

  it("does not run again when reopened, unless asked", async () => {
    await openSchematic();
    await openSchematic();
    expect(bridge.generate).toHaveBeenCalledTimes(1);
    await openSchematic({ refresh: true });
    expect(bridge.generate).toHaveBeenCalledTimes(2);
  });

  it("keeps the module on screen across a refresh and starts over for another project", async () => {
    bridge.generate.mockResolvedValue({ record: record(), data: wrapData() });
    await openSchematic();
    const child = wrapData().index.modules.find((m) => !m.is_top)!.name;
    const { showModule } = await import("./api.ts");
    showModule(child);
    expect(schematicStore.get().trail).toEqual(["wrap", child]);
    await generateSchematic();
    expect(schematicStore.get().trail).toEqual(["wrap", child]);
    projectStore.set((s) => ({ ...s, info: { ...s.info!, root: "/other" } }));
    await openSchematic();
    expect(schematicStore.get().trail).toEqual(["wrap"]);
    expect(schematicStore.get().root).toBe("/other");
  });

  it("reports a failed pass with Yosys' first errors", async () => {
    bridge.generate.mockResolvedValue({
      record: record({ ok: false, summary: "yosys failed (1 error(s))", diagnostics: [{ severity: "error", tool: "yosys", message: "Module `counter' not found", file: null, line: null, column: null, code: null } as never] }),
      data: null,
    });
    const view = render(<SchematicTab />);
    await act(async () => {
      await openSchematic();
    });
    expect(schematicStore.get().status).toBe("error");
    expect((await screen.findByRole("alert")).textContent).toContain("Module `counter' not found");
    view.unmount();
  });

  it("reports a pass that could not run at all", async () => {
    bridge.generate.mockRejectedValue(new Error("yosys not found. Install it or run `indie setup`."));
    await generateSchematic();
    expect(schematicStore.get()).toMatchObject({ status: "error", error: "yosys not found. Install it or run `indie setup`." });
  });

  it("needs an open project", async () => {
    projectStore.set((s) => ({ ...s, info: null }));
    await generateSchematic();
    expect(schematicStore.get().error).toBe("Open a project first.");
    expect(bridge.generate).not.toHaveBeenCalled();
  });

  it("cancels the running pass by its run id and keeps an earlier schematic", async () => {
    await generateSchematic();
    let finish: (g: Generated) => void = () => undefined;
    bridge.generate.mockReturnValueOnce(new Promise<Generated>((r) => (finish = r)));
    const running = generateSchematic();
    await waitFor(() => expect(schematicStore.get().status).toBe("running"));
    const runId = schematicStore.get().runId!;
    await cancelSchematic();
    expect(bridge.cancel).toHaveBeenCalledWith(runId);
    finish({ record: record({ ok: false, summary: "cancelled" }), data: null });
    await running;
    expect(schematicStore.get()).toMatchObject({ status: "ready", runId: null });
    expect(schematicStore.get().data).not.toBeNull();
  });

  it("ignores a second request while one runs", async () => {
    let finish: (g: Generated) => void = () => undefined;
    bridge.generate.mockReturnValueOnce(new Promise<Generated>((r) => (finish = r)));
    const first = generateSchematic();
    await generateSchematic();
    expect(bridge.generate).toHaveBeenCalledTimes(1);
    finish({ record: record(), data: counterData() });
    await first;
  });
});

// ---- the tab ----------------------------------------------------------------------------

describe("the tab", () => {
  it("draws the counter and lists its module", async () => {
    const { container } = await openAndDraw();
    for (const n of ["clk", "rst", "en", "count"]) expect(cellEl(container, n)).not.toBeNull();
    expect(container.querySelectorAll('g[s\\:type="add"]')).toHaveLength(1);
    expect(screen.getByRole("navigation", { name: "Module path" }).textContent).toContain("counter");
  }, 30000);

  it("clicking the adder opens the editor at its line", async () => {
    const { container } = await openAndDraw();
    const add = container.querySelector('g[s\\:type="add"]')!;
    click(add.querySelector("circle")!);
    await waitFor(() => expect(revealStore.get()).toMatchObject({ line: 15, column: 22 }));
    expect(api.readFile).toHaveBeenCalledWith("/proj/rtl/counter.v");
    expect(schematicStore.get().selected).toEqual({ kind: "cell", name: add.id.slice(5) });
    expect(add.classList.contains("sch-sel")).toBe(true);
  }, 30000);

  it("clicking a port opens its declaration; clicking empty space clears the selection", async () => {
    const { container } = await openAndDraw();
    click(cellEl(container, "clk")!.querySelector("path")!);
    await waitFor(() => expect(revealStore.get()).toMatchObject({ line: 6 }));
    click(screen.getByTestId("schematic-viewport"));
    expect(schematicStore.get().selected).toBeNull();
    expect(cellEl(container, "clk")!.classList.contains("sch-sel")).toBe(false);
  }, 30000);

  it("a drag pans and does not count as a click", async () => {
    const { container } = await openAndDraw();
    const stage = screen.getByTestId("schematic-stage");
    const before = stage.style.transform;
    const target = cellEl(container, "clk")!.querySelector("path")!;
    fireEvent.pointerDown(target, { button: 0, clientX: 10, clientY: 10 });
    fireEvent.pointerMove(target, { clientX: 60, clientY: 40 });
    fireEvent.pointerUp(target, { button: 0, clientX: 60, clientY: 40 });
    expect(stage.style.transform).not.toBe(before);
    expect(schematicStore.get().selected).toBeNull();
  }, 30000);

  it("a two-finger swipe pans (no zoom), and Fit brings the drawing back", async () => {
    await openAndDraw();
    const viewport = screen.getByTestId("schematic-viewport");
    const stage = screen.getByTestId("schematic-stage");
    const fitted = stage.style.transform;
    const scaleOf = (t: string) => /scale\(([\d.]+)\)/.exec(t)![1];
    fireEvent.wheel(viewport, { deltaX: 30, deltaY: -300, clientX: 50, clientY: 50 });
    expect(stage.style.transform).not.toBe(fitted);
    expect(scaleOf(stage.style.transform)).toBe(scaleOf(fitted));
    fireEvent.click(screen.getByRole("button", { name: "Fit" }));
    expect(stage.style.transform).toBe(fitted);
    const zoomIn = stage.style.transform;
    fireEvent.click(screen.getByRole("button", { name: "Zoom in" }));
    expect(stage.style.transform).not.toBe(zoomIn);
  }, 30000);

  it("a touchpad pinch (ctrl+wheel, small steps) zooms visibly", async () => {
    await openAndDraw();
    const viewport = screen.getByTestId("schematic-viewport");
    const stage = screen.getByTestId("schematic-stage");
    const scale = () => Number(/scale\(([\d.]+)\)/.exec(stage.style.transform)![1]);
    const before = scale();
    for (let i = 0; i < 5; i++) fireEvent.wheel(viewport, { deltaY: -4, ctrlKey: true, clientX: 50, clientY: 50 });
    expect(scale() / before).toBeGreaterThan(1.2);
    // ctrl with a mouse wheel (big steps) is clamped: one notch is under 1.6x.
    const mid = scale();
    fireEvent.wheel(viewport, { deltaY: -120, ctrlKey: true, clientX: 50, clientY: 50 });
    expect(scale() / mid).toBeLessThan(1.6);
  }, 30000);

  it("search selects a cell and Enter takes the first hit", async () => {
    const { container } = await openAndDraw();
    const box = screen.getByLabelText("Find cell or net");
    fireEvent.change(box, { target: { value: "add" } });
    const list = screen.getByRole("listbox", { name: "Search results" });
    expect(within(list).getAllByRole("option").length).toBeGreaterThan(0);
    fireEvent.keyDown(box, { key: "Enter" });
    const sel = schematicStore.get().selected!;
    expect(sel.kind).toBe("cell");
    expect(cellEl(container, sel.name)!.getAttribute("s:type")).toBe("add");
    expect((box as HTMLInputElement).value).toBe("");
  }, 30000);

  it("search finds a net and highlights its wires", async () => {
    const { container } = await openAndDraw();
    fireEvent.change(screen.getByLabelText("Find cell or net"), { target: { value: "count" } });
    // `count` is both a port and a net of the same name; the port is the hit.
    const hits = within(screen.getByRole("listbox")).getAllByRole("option");
    expect(hits[0]!.textContent).toContain("port");
    fireEvent.click(hits[0]!);
    expect(schematicStore.get().selected).toEqual({ kind: "cell", name: "count" });
    // An internal named net is selected as a net.
    const { selectItem } = await import("./api.ts");
    act(() => selectItem({ kind: "net", name: "count" }));
    await waitFor(() => expect(container.querySelectorAll(".sch-net").length).toBeGreaterThan(0));
  }, 30000);

  it("says so when nothing matches", async () => {
    await openAndDraw();
    fireEvent.change(screen.getByLabelText("Find cell or net"), { target: { value: "zzzz" } });
    expect(screen.getByText("No cell or net matches")).toBeTruthy();
  }, 30000);
});

describe("the states of the tab", () => {
  it("offers one action when nothing is built yet, and builds on it", async () => {
    render(<SchematicTab />);
    expect(screen.getByText("No schematic yet")).toBeTruthy();
    const build = screen.getByRole("button", { name: "Build schematic" });
    fireEvent.click(build);
    await waitFor(() => expect(bridge.generate).toHaveBeenCalledTimes(1));
  });

  it("says in words that Yosys is running, with a way to stop it", async () => {
    let finish: (g: Generated) => void = () => undefined;
    bridge.generate.mockReturnValueOnce(new Promise<Generated>((r) => (finish = r)));
    render(<SchematicTab />);
    void generateSchematic();
    expect(await screen.findByText("Building the schematic")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Cancel" })).toBeTruthy();
    finish({ record: record(), data: counterData() });
  });

  it("explains a failure in plain words and retries on the button", async () => {
    bridge.generate.mockRejectedValueOnce(new Error("yosys not found. Install it or run `indie setup`."));
    render(<SchematicTab />);
    await generateSchematic();
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("No schematic");
    expect(alert.textContent).toContain("yosys not found");
    fireEvent.click(within(alert).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(bridge.generate).toHaveBeenCalledTimes(2));
  });
});

describe("hierarchy and the size guard", () => {
  it("double-clicking an instance opens its module, and the breadcrumb goes back up", async () => {
    bridge.generate.mockResolvedValue({ record: record(), data: wrapData() });
    const { container } = await openAndDraw();
    expect(cellEl(container, "u_cnt")).not.toBeNull();
    // As in a browser under pointer capture: the down lands on the cell, the double-click on the viewport.
    click(cellEl(container, "u_cnt")!.querySelector("rect, path")!);
    fireEvent.doubleClick(screen.getByTestId("schematic-viewport"));
    await waitFor(() => expect(schematicStore.get().trail).toHaveLength(2));
    await waitFor(() => expect(cellEl(container, "u_cnt")).toBeNull());
    await waitFor(() => expect(container.querySelectorAll('g[s\\:type="add"]')).toHaveLength(1), { timeout: 20000 });
    const crumbs = screen.getByRole("navigation", { name: "Module path" });
    expect(crumbs.textContent).toContain("counter (WIDTH=8)");
    fireEvent.click(within(crumbs).getByRole("button", { name: "wrap" }));
    expect(schematicStore.get().trail).toEqual(["wrap"]);
  }, 60000);

  it("the Hierarchy button lists the instances and opens one", async () => {
    bridge.generate.mockResolvedValue({ record: record(), data: wrapData() });
    await openAndDraw();
    fireEvent.click(screen.getByRole("button", { name: "Hierarchy" }));
    const tree = screen.getByRole("list", { name: "Module hierarchy" });
    expect(tree.textContent).toContain("u_cnt");
    expect(tree.textContent).toContain("counter (WIDTH=8)");
    fireEvent.click(within(tree).getByTitle("Show the schematic of counter (WIDTH=8)"));
    expect(schematicStore.get().trail).toHaveLength(2);
    expect(screen.queryByRole("list", { name: "Module hierarchy" })).toBeNull();
  }, 60000);

  function bigData(cells: number): SchematicData {
    const data = wrapData();
    const top = data.index.modules[0]!;
    const filler = Array.from({ length: cells }, (_, i) => ({ name: `g${i}`, type: "$and", instance_of: null, src: [] }));
    top.cells = [...top.cells, ...filler];
    return data;
  }

  it("a module above the limit shows its hierarchy instead of a drawing, and can be forced", async () => {
    bridge.generate.mockResolvedValue({ record: record(), data: bigData(300) });
    const { container } = render(<SchematicTab />);
    await act(async () => {
      await openSchematic();
    });
    expect(screen.getByText("wrap is big")).toBeTruthy();
    expect(container.querySelector(".sch__stage svg")).toBeNull();
    expect(screen.getByRole("list", { name: "Module hierarchy" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Draw 301 cells anyway/ }));
    await waitFor(() => expect(container.querySelector(".sch__stage svg")).not.toBeNull(), { timeout: 30000 });
  }, 60000);

  it("a huge module cannot be forced", async () => {
    bridge.generate.mockResolvedValue({ record: record(), data: bigData(1600) });
    const { container } = render(<SchematicTab />);
    await act(async () => {
      await openSchematic();
    });
    expect(screen.getByText("wrap is too big to draw")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /anyway/ })).toBeNull();
    expect(container.querySelector(".sch__stage svg")).toBeNull();
  });
});

// ---- cross-probing from the editor --------------------------------------------------------

describe("editor line to cells", () => {
  it("highlights the adder for line 15 and clears for a line without hardware", async () => {
    const { container } = await openAndDraw();
    act(() => highlightEditorLine("/proj/rtl/counter.v", 15));
    await waitFor(() => expect(container.querySelectorAll(".sch-line")).toHaveLength(1));
    expect(container.querySelector(".sch-line")!.getAttribute("s:type")).toBe("add");
    act(() => highlightEditorLine("/proj/rtl/counter.v", 1));
    await waitFor(() => expect(container.querySelectorAll(".sch-line")).toHaveLength(0));
  }, 30000);

  it("does nothing while the viewer is closed or for another file", async () => {
    await generateSchematic();
    highlightEditorLine("/proj/rtl/counter.v", 15);
    expect(schematicStore.get().lineItems).toEqual([]);
    await openSchematic();
    highlightEditorLine("/proj/rtl/other.v", 15);
    expect(schematicStore.get().lineItems).toEqual([]);
  });

  it("Show in schematic switches to the module that holds the line", async () => {
    bridge.generate.mockResolvedValue({ record: record(), data: wrapData() });
    await openSchematic();
    const found = await showInSchematic("/proj/rtl/counter.v", 15);
    expect(found).toBe(1);
    const s = schematicStore.get();
    expect(s.trail).toHaveLength(2);
    expect(s.lineItems).toHaveLength(1);
    expect(s.focus?.selection.kind).toBe("cell");
    expect(tabsStore.get().activeId).toBe(SCHEMATIC_TAB_ID);
  });

  it("Show in schematic says so when the line made no hardware", async () => {
    await openSchematic();
    expect(await showInSchematic("/proj/rtl/counter.v", 1)).toBe(0);
    expect(schematicStore.get().notice).toContain("line 1");
  });
});

describe("editor hooks", () => {
  it("adds the action, highlights after the cursor rests, and cleans up", async () => {
    const { installEditorSync, ACTION_ID } = await import("./editorSync.ts");
    await openSchematic();
    const ed = makeEditor("/proj/rtl/counter.v", 15);
    editors.push(ed);
    vi.useFakeTimers();
    const off = await installEditorSync();
    expect(ed.actions.map((a) => a.id)).toEqual([ACTION_ID]);
    expect(ed.actions[0]!.label).toBe("Show in schematic");

    // Rapid cursor moves count once, after the pause.
    ed.cursorListeners[0]!({ position: { lineNumber: 12 } });
    ed.cursorListeners[0]!({ position: { lineNumber: 15 } });
    expect(schematicStore.get().lineItems).toEqual([]);
    vi.advanceTimersByTime(200);
    expect(schematicStore.get().lineItems).toHaveLength(1);

    // An editor created later is hooked too.
    const later = makeEditor("/proj/rtl/counter.v");
    createListeners[0]!(later);
    expect(later.actions).toHaveLength(1);

    off();
    expect(ed.actions).toHaveLength(0);
    expect(ed.cursorListeners).toHaveLength(0);
    expect(createListeners).toHaveLength(0);
  });

  it("the action shows the cursor line", async () => {
    const { installEditorSync } = await import("./editorSync.ts");
    await openSchematic();
    const ed = makeEditor("/proj/rtl/counter.v", 15);
    editors.push(ed);
    const off = await installEditorSync();
    ed.actions[0]!.run(ed);
    await waitFor(() => expect(schematicStore.get().lineItems).toHaveLength(1));
    off();
  });

  it("ignores editors without a file model", async () => {
    const { installEditorSync } = await import("./editorSync.ts");
    await openSchematic();
    const ed = makeEditor(null);
    editors.push(ed);
    vi.useFakeTimers();
    const off = await installEditorSync();
    ed.cursorListeners[0]!({ position: { lineNumber: 15 } });
    vi.advanceTimersByTime(200);
    expect(schematicStore.get().lineItems).toEqual([]);
    off();
  });
});

describe("Output panel button", () => {
  it("appears after a successful synth run and opens the schematic", async () => {
    const synth = record({ op: "synth" });
    runsStore.set({ ...runsStore.get(), last: { op: "synth", record: synth } });
    render(<OutputPanel />);
    fireEvent.click(screen.getByRole("button", { name: "Schematic" }));
    await waitFor(() => expect(bridge.generate).toHaveBeenCalled());
    expect(tabsStore.get().tabs.some((t) => t.id === SCHEMATIC_TAB_ID)).toBe(true);
  });

  it("is not shown for other runs or a failed synth", () => {
    runsStore.set({ ...runsStore.get(), last: { op: "sim", record: record({ op: "sim" }) } });
    const { rerender } = render(<OutputPanel />);
    expect(screen.queryByRole("button", { name: "Schematic" })).toBeNull();
    runsStore.set({ ...runsStore.get(), last: { op: "synth", record: record({ op: "synth", ok: false }) } });
    rerender(<OutputPanel />);
    expect(screen.queryByRole("button", { name: "Schematic" })).toBeNull();
  });
});
