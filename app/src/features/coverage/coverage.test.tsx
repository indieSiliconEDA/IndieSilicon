// Coverage: loading and switching, the per-file lookup, the editor gutter (with a fake Monaco),
// the side bar view and the percentage in the project tree. `tests/fixtures/coverage.json` is
// written by the Rust test, so the parser cannot drift from the backend.

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { tabsStore } from "../../core/tabs.ts";
import { setApi } from "../../ipc/index.ts";
import type { IndieApi, RunRecord } from "../../ipc/index.ts";
import { resetEditorState } from "../editor/api.ts";
import { projectStore } from "../project/api.ts";
import { ProjectSideBar } from "../project/ProjectTree.tsx";
import { runsStore } from "../runs/api.ts";
import { parseCoverage, setTestsBridge } from "../tests/bridge.ts";
import type { CoverageReport, TestsBridge } from "../tests/bridge.ts";
import { parseListing } from "../tests/parse.ts";
import { refreshTests, resetTestsState } from "../tests/api.ts";
import { coverageStore, fileCoverage, hasCoverage, reloadCoverage, runCoverage, setCoverageShown, startCoverage, toggleCoverage } from "./api.ts";
import { CoverageView } from "./CoverageView.tsx";
import { marksFor } from "./decorations.ts";
import { CoverageStatus } from "./StatusItem.tsx";

// ---- a fake Monaco: just enough surface for the gutter ----------------------------------

interface FakeEditor {
  model: { uri: { fsPath: string }; getLineCount: () => number } | null;
  sets: Array<Array<{ range: { startLineNumber: number }; options: { linesDecorationsClassName: string; className?: string } }>>;
  cleared: number;
  disposed: Array<() => void>;
}

const editors: FakeEditor[] = [];
const createListeners: Array<(ed: unknown) => void> = [];

function makeEditor(fsPath: string, lines: number): FakeEditor {
  const ed: FakeEditor = { model: { uri: { fsPath }, getLineCount: () => lines }, sets: [], cleared: 0, disposed: [] };
  return Object.assign(ed, {
    getModel: () => ed.model,
    createDecorationsCollection: () => ({
      set: (d: FakeEditor["sets"][number]) => ed.sets.push(d),
      clear: () => (ed.cleared += 1),
    }),
    onDidChangeModel: () => ({ dispose: () => undefined }),
    onDidDispose: (cb: () => void) => ed.disposed.push(cb),
  });
}

vi.mock("monaco-editor/editor/editor.api", () => ({
  Range: class {
    startLineNumber: number;
    constructor(startLineNumber: number) {
      this.startLineNumber = startLineNumber;
    }
  },
  editor: {
    getEditors: () => editors,
    onDidCreateEditor: (cb: (ed: unknown) => void) => {
      createListeners.push(cb);
      return { dispose: () => undefined };
    },
  },
}));

const fixtures = import.meta.glob("../tests/fixtures/*.json", { eager: true, import: "default" });
const reportFixture = (): CoverageReport => parseCoverage(fixtures["../tests/fixtures/coverage.json"])!;

const ROOT = "/proj";

function fakeBridge(report: CoverageReport | null = reportFixture()): TestsBridge & { report: CoverageReport | null } {
  const b = {
    report,
    list: vi.fn(() => Promise.resolve(parseListing(fixtures["../tests/fixtures/listing_plain.json"]))),
    run: vi.fn(),
    runSim: vi.fn(() => Promise.reject(new Error("coverage needs Verilator, which was not found (verilator is not installed)"))),
    cancel: vi.fn(() => Promise.resolve(true)),
    coverage: vi.fn(() => Promise.resolve(b.report)),
    onEvent: vi.fn(() => Promise.resolve(() => undefined)),
  };
  return b as unknown as TestsBridge & { report: CoverageReport | null };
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

function simRecord(over: Partial<RunRecord> = {}): RunRecord {
  return {
    op: "sim",
    ok: true,
    summary: "PASS (verilator, 1589 ms), coverage 66.7%",
    run_dir: `${ROOT}/runs/sim/20261127-100000`,
    started: "2026-11-27T10:00:00+00:00",
    duration_ms: 1600,
    commands: [],
    diagnostics: [],
    metrics: { coverage: { total_pct: 66.7 } },
    artifacts: [`${ROOT}/runs/sim/20261127-100000/coverage.json`],
    ...over,
  };
}

let bridge: ReturnType<typeof fakeBridge>;
let previous: TestsBridge;

beforeEach(() => {
  setApi(fakeApi());
  bridge = fakeBridge();
  previous = setTestsBridge(bridge);
  projectStore.set({
    info: { name: "counter", root: ROOT, top: "counter", backends: [] },
    tree: [
      { name: "rtl", path: `${ROOT}/rtl`, kind: "dir", children: [{ name: "counter.v", path: `${ROOT}/rtl/counter.v`, kind: "file" }] },
      { name: "indie.toml", path: `${ROOT}/indie.toml`, kind: "file" },
    ],
    loading: false,
    error: null,
  });
  runsStore.set({ current: null, lines: [], dropped: 0, latest: {}, last: null });
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
  resetEditorState();
  resetTestsState();
  coverageStore.set({ report: null, shown: false, loading: false, message: null });
  editors.length = 0;
  createListeners.length = 0;
});

afterEach(() => {
  cleanup();
  setTestsBridge(previous);
  projectStore.set({ info: null, tree: [], loading: false, error: null });
});

// ---- pure -------------------------------------------------------------------------------

describe("marks", () => {
  it("reads the report fixture: the lines that were hit and the ones that never were", () => {
    const r = reportFixture();
    expect(r.total_pct).toBeCloseTo(66.67, 1);
    expect(r.files).toEqual([{ path: "/proj/rtl/counter.v", line_pct: expect.any(Number), hit: [6, 9], miss: [7] }]);
  });

  it("rejects a response with the wrong shape", () => {
    expect(() => parseCoverage({ run_dir: "x", total_pct: "high", files: [] })).toThrow(/unexpected/);
    expect(() => parseCoverage({ run_dir: "x", total_pct: 1, files: [{ path: "a", line_pct: 1, hit: "1", miss: [] }] })).toThrow(/files\[0\]/);
    expect(parseCoverage(null)).toBeNull();
  });

  it("marks hit and missed lines, ignoring lines the file no longer has", () => {
    const marks = marksFor({ line_pct: 50, hit: [2, 3, 40], miss: [3, 5, 0] }, 10);
    expect(marks).toEqual([
      { line: 2, kind: "hit" },
      { line: 3, kind: "hit" },
      { line: 5, kind: "miss" },
    ]);
    expect(marksFor(null, 10)).toEqual([]);
  });

  it("knows whether a run collected coverage", () => {
    expect(hasCoverage(simRecord())).toBe(true);
    expect(hasCoverage(simRecord({ metrics: {}, artifacts: [`${ROOT}/runs/sim/1/coverage.json`] }))).toBe(true);
    expect(hasCoverage(simRecord({ metrics: {}, artifacts: [] }))).toBe(false);
  });
});

// ---- state ------------------------------------------------------------------------------

describe("coverage state", () => {
  it("shows nothing until coverage is switched on, then finds a file with either slash style or drive case", async () => {
    await reloadCoverage();
    expect(fileCoverage(`${ROOT}/rtl/counter.v`)).toBeNull();
    setCoverageShown(true);
    expect(fileCoverage(`${ROOT}/rtl/counter.v`)).toMatchObject({ hit: [6, 9], miss: [7] });
    expect(fileCoverage("\\proj\\rtl\\counter.v")).not.toBeNull();
    coverageStore.set((s) => ({ ...s, report: { ...s.report!, files: [{ path: "F:\\proj\\rtl\\counter.v", line_pct: 50, hit: [1], miss: [] }] } }));
    expect(fileCoverage("f:/proj/rtl/counter.v")).not.toBeNull();
    expect(fileCoverage(`${ROOT}/rtl/other.v`)).toBeNull();
  });

  it("the toggle loads the newest report and turns the marks on", async () => {
    await toggleCoverage();
    expect(bridge.coverage).toHaveBeenCalledWith(ROOT);
    expect(coverageStore.get()).toMatchObject({ shown: true, message: null });
    expect(coverageStore.get().report?.total_pct).toBeCloseTo(66.67, 1);
    await toggleCoverage();
    expect(coverageStore.get().shown).toBe(false);
  });

  it("with no coverage run yet there is no error: the empty state says what to do", async () => {
    bridge.report = null;
    await toggleCoverage();
    expect(coverageStore.get().message).toBeNull();
    render(<CoverageView />);
    expect(screen.getByText("No coverage data yet")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("a read error is shown, not swallowed", async () => {
    (bridge.coverage as ReturnType<typeof vi.fn>).mockRejectedValueOnce(new Error("runs/sim/1/coverage.json is not a coverage report"));
    await reloadCoverage();
    expect(coverageStore.get().message).toContain("not a coverage report");
  });

  it("Run Sim with coverage: when Verilator is missing the reason is shown", async () => {
    await runCoverage();
    expect(bridge.runSim).toHaveBeenCalledWith({ root: ROOT, coverage: true, runId: expect.any(String) });
    expect(coverageStore.get().message).toContain("coverage needs Verilator, which was not found");
    expect(coverageStore.get().shown).toBe(false);
  });

  it("a successful coverage run shows the new report", async () => {
    await refreshTests();
    (bridge.runSim as ReturnType<typeof vi.fn>).mockResolvedValueOnce(simRecord());
    await runCoverage();
    expect(coverageStore.get()).toMatchObject({ shown: true });
    expect(coverageStore.get().report).not.toBeNull();
  });

  it("a coverage run that failed to compile reports why and shows nothing", async () => {
    await refreshTests();
    (bridge.runSim as ReturnType<typeof vi.fn>).mockResolvedValueOnce(
      simRecord({ ok: false, summary: "verilator compile failed (1 problem(s))", metrics: {}, artifacts: [], diagnostics: [{ severity: "error", tool: "verilator", message: "syntax error" }] }),
    );
    await runCoverage();
    expect(coverageStore.get().message).toBe("verilator compile failed (1 problem(s)): syntax error");
    expect(coverageStore.get().shown).toBe(false);
  });

  it("reloads when the toolbar's Sim finishes with coverage, and clears on another project", async () => {
    const off = startCoverage();
    const { handleRunFinished } = await import("../runs/api.ts");
    runsStore.set((s) => ({ ...s, current: { runId: "r1", op: "sim", cancelling: false } }));
    handleRunFinished({ run_id: "r1", record: simRecord() });
    await waitFor(() => expect(coverageStore.get().report).not.toBeNull());

    // A plain simulation without coverage leaves the report alone.
    bridge.report = null;
    runsStore.set((s) => ({ ...s, current: { runId: "r2", op: "sim", cancelling: false } }));
    handleRunFinished({ run_id: "r2", record: simRecord({ metrics: {}, artifacts: [] }) });
    expect(coverageStore.get().report).not.toBeNull();

    projectStore.set((s) => ({ ...s, info: { name: "other", root: "/other", top: "x", backends: [] } }));
    expect(coverageStore.get().report).toBeNull();
    off();
  });
});

// ---- editor gutter ----------------------------------------------------------------------

describe("editor gutter", () => {
  it("decorates open and new editors of a covered file, and follows the switch", async () => {
    const { installGutter } = await import("./gutter.ts");
    const open = makeEditor("/proj/rtl/counter.v", 12);
    const other = makeEditor("/proj/rtl/other.v", 12);
    editors.push(open as never, other as never);
    await reloadCoverage();
    const off = await installGutter();

    // Hidden: nothing is marked.
    expect(open.sets.at(-1) ?? []).toEqual([]);
    act(() => setCoverageShown(true));
    const last = open.sets.at(-1)!;
    expect(last.map((d) => [d.range.startLineNumber, d.options.linesDecorationsClassName, d.options.className])).toEqual([
      [6, "cov-gutter cov-gutter--hit", undefined],
      [7, "cov-gutter cov-gutter--miss", "cov-line--miss"],
      [9, "cov-gutter cov-gutter--hit", undefined],
    ]);
    expect(other.sets.at(-1) ?? []).toEqual([]);

    // An editor created later gets the marks as well.
    const later = makeEditor("/proj/rtl/counter.v", 12);
    createListeners.forEach((cb) => cb(later));
    expect(later.sets.at(-1)).toHaveLength(3);

    // A shorter file than the report (edited since) only gets the lines it has.
    const short = makeEditor("/proj/rtl/counter.v", 6);
    createListeners.forEach((cb) => cb(short));
    expect(short.sets.at(-1)!.map((d) => d.range.startLineNumber)).toEqual([6]);

    act(() => setCoverageShown(false));
    expect(open.sets.at(-1)).toEqual([]);
    off();
  });
});

// ---- views ------------------------------------------------------------------------------

describe("CoverageView", () => {
  it("shows the total and the files, and a file opens in the editor", async () => {
    await refreshTests();
    await reloadCoverage();
    setCoverageShown(true);
    render(<CoverageView />);
    expect(screen.getByLabelText("Total line coverage").textContent).toBe("66.7%");
    const list = screen.getByRole("list", { name: "Coverage per file" });
    fireEvent.click(within(list).getByRole("listitem", { name: /rtl\/counter\.v/ }));
    await waitFor(() => expect(tabsStore.get().tabs.some((t) => t.kind === "file" && String(t.params?.["path"]).endsWith("rtl/counter.v"))).toBe(true));
  });

  it("the checkbox toggles it and the button runs with coverage, on an Icarus project too (no hint to change [sim])", async () => {
    await refreshTests();
    render(<CoverageView />);
    expect(screen.queryByText(/set simulator/i)).toBeNull();
    fireEvent.click(screen.getByRole("checkbox", { name: /Show coverage/ }));
    await waitFor(() => expect(coverageStore.get().shown).toBe(true));
    fireEvent.click(screen.getByRole("button", { name: "Run Sim with coverage" }));
    await waitFor(() => expect(bridge.runSim).toHaveBeenCalled());
    expect((await screen.findByRole("alert")).textContent).toContain("coverage needs Verilator");
  });

  it("asks for a project when none is open", () => {
    projectStore.set({ info: null, tree: [], loading: false, error: null });
    render(<CoverageView />);
    expect(screen.getByText("Open a project to see coverage.")).toBeTruthy();
  });

  it("the status bar item shows the total and switches the marks", async () => {
    await reloadCoverage();
    render(<CoverageStatus />);
    expect(screen.getByText("coverage off")).toBeTruthy();
    fireEvent.click(screen.getByRole("button"));
    expect(await screen.findByText("coverage 66.7%")).toBeTruthy();
  });
});

describe("project tree", () => {
  it("shows the percentage next to a covered file while coverage is on, and only then", async () => {
    await reloadCoverage();
    const { rerender } = render(<ProjectSideBar />);
    // Folders start closed: open rtl/.
    fireEvent.click(screen.getByText("rtl"));
    expect(screen.queryByText("66.7%")).toBeNull();

    act(() => setCoverageShown(true));
    rerender(<ProjectSideBar />);
    const row = screen.getByText("counter.v").closest("button")!;
    expect(within(row).getByText("66.7%")).toBeTruthy();
    // A file without coverage has no badge.
    expect(within(screen.getByText("indie.toml").closest("button")!).queryByText(/%/)).toBeNull();

    act(() => setCoverageShown(false));
    expect(screen.queryByText("66.7%")).toBeNull();
  });
});
