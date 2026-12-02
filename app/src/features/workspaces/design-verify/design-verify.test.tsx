import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { layoutStore, setStage } from "../../../core/layout.ts";
import { contributions, registerFeature } from "../../../core/registry.ts";
import { tabsStore } from "../../../core/tabs.ts";
import { parseProjectStatus, setApi } from "../../../ipc/index.ts";
import type { IndieApi, ProjectStatus, RunRecord } from "../../../ipc/index.ts";
import { Shell } from "../../../shell/Shell.tsx";
import { openFile, resetEditorState } from "../../editor/api.ts";
import { outlineStore } from "../../editor/lsp/outline.ts";
import type { Problem } from "../../problems/api.ts";
import { projectStore } from "../../project/api.ts";
import { runsStore } from "../../runs/api.ts";
import { EMPTY_STATUS, statusStore } from "../../stages/api.ts";
import { resetTestsState, testsStore } from "../../tests/api.ts";
import type { TestEntry } from "../../tests/api.ts";
import { DesignInspector, VerifyInspector } from "./Inspectors.tsx";
import { PRESETS } from "./presets.ts";
import { enterStage } from "./index.tsx";
import { clearSubject, selectCheck, selectProblem, selectTest, subjectStore } from "./selection.ts";
import { STATE, VERIFY_TASKS } from "./tasks.ts";
import { VerifyTasks } from "./VerifyTasks.tsx";

const fixtures = import.meta.glob("../../../ipc/fixtures/project_status_*.json", { eager: true, import: "default" });
const status = (kind: "empty" | "mixed" | "learning"): ProjectStatus => parseProjectStatus(fixtures[`../../../ipc/fixtures/project_status_${kind}.json`]);

const calls: string[] = [];
const COMMANDS = ["run.lint", "run.sim", "tests.runAll", "coverage.run"];
const ROOT = "/proj";

const record = (op: string, over: Partial<RunRecord> = {}): RunRecord => ({
  op,
  ok: true,
  summary: `${op} summary`,
  run_dir: `runs/${op}/20261126-100000`,
  started: "2026-11-26T10:00:00+00:00",
  duration_ms: 10,
  commands: [],
  diagnostics: [],
  metrics: {},
  artifacts: [],
  ...over,
});

const entry = (over: Partial<TestEntry> = {}): TestEntry => ({
  id: "test_counter.test_reset",
  kind: "cocotb",
  module: "test_counter",
  name: "test_reset",
  file: `${ROOT}/tests/test_counter.py`,
  line: 10,
  skip: false,
  expectFail: false,
  parametrized: false,
  phase: "fail",
  durationMs: 1500,
  message: "assert 3 == 4",
  failFile: `${ROOT}/tests/test_counter.py`,
  failLine: 42,
  seed: 7,
  ...over,
});

const openProject = () => act(() => projectStore.set({ info: { name: "demo", root: ROOT, top: "counter", backends: [] }, tree: [], loading: false, error: null }));

beforeEach(() => {
  calls.length = 0;
  act(() => {
    registerFeature({ id: "test-cmds", commands: COMMANDS.map((id) => ({ id, title: id, run: () => void calls.push(id) })) });
    projectStore.set({ info: null, tree: [], loading: false, error: null });
    statusStore.set(EMPTY_STATUS);
    runsStore.set({ current: null, lines: [], dropped: 0, latest: {}, last: null });
    clearSubject();
    tabsStore.set({ tabs: [], activeId: null, dirty: {} });
    outlineStore.set({ path: null, items: [], loading: false, note: null });
    layoutStore.set((s) => ({ ...s, bottomPanel: "logs", bottomOpen: true }));
  });
  resetTestsState();
  resetEditorState();
});

afterEach(() => {
  cleanup();
  act(() => setStage("design"));
});

// ---- presets ---------------------------------------------------------------------------

describe("stage presets", () => {
  async function freshLayout(saved?: object) {
    localStorage.clear();
    if (saved) localStorage.setItem("indie.layout.v2", JSON.stringify(saved));
    vi.resetModules();
    return import("../../../core/layout.ts");
  }
  afterEach(() => localStorage.clear());

  it("applies the preset of a stage the first time, to the current and to a parked stage", async () => {
    const L = await freshLayout();
    L.registerStagePreset("design", PRESETS.design!);
    L.registerStagePreset("verify", PRESETS.verify!);
    expect(L.layoutStore.get()).toMatchObject({ leftActivity: "project", bottomPanel: "messages", bottomHeight: 180, rightActivity: null });
    L.setStage("verify");
    expect(L.layoutStore.get()).toMatchObject({ leftActivity: "tests", leftWidth: 300, bottomPanel: "logs", bottomOpen: true, bottomHeight: 220 });
  });

  it("applies only once: a later change by the user is not overwritten", async () => {
    const L = await freshLayout();
    L.registerStagePreset("design", PRESETS.design!);
    L.setSize("leftWidth", 400);
    L.registerStagePreset("design", { ...PRESETS.design!, leftWidth: 260 });
    expect(L.layoutStore.get().leftWidth).toBe(400);
  });

  it("never overrides a layout the user saved", async () => {
    const L = await freshLayout({ stage: "design", layouts: { design: { leftWidth: 333 }, verify: { leftActivity: "coverage", leftWidth: 200 } } });
    L.registerStagePreset("design", PRESETS.design!);
    L.registerStagePreset("verify", PRESETS.verify!);
    expect(L.layoutStore.get()).toMatchObject({ leftWidth: 333, bottomPanel: "logs" });
    L.setStage("verify");
    expect(L.layoutStore.get()).toMatchObject({ leftActivity: "coverage", leftWidth: 200, bottomHeight: 240 });
  });
});

// ---- Verify tasks browser --------------------------------------------------------------

const rows = () => within(screen.getByRole("list", { name: "Verify steps" })).getAllByRole("listitem");

describe("Verify tasks", () => {
  it.each(["empty", "mixed", "learning"] as const)("shows every step with its state as text (%s fixture)", (kind) => {
    openProject();
    act(() => statusStore.set(status(kind)));
    render(<VerifyTasks />);
    const verify = status(kind).stages.find((s) => s.stage === "verify")!;
    expect(rows()).toHaveLength(VERIFY_TASKS.length);
    VERIFY_TASKS.forEach((t, i) => {
      const state = verify.checks.find((c) => c.id === t.id)?.state ?? "not_run";
      expect(rows()[i]!.textContent, t.label).toContain(t.label);
      expect(rows()[i]!.textContent, t.label).toContain(STATE[state].text);
    });
  });

  it("reads the mixed project: lint warns, simulation passes, the rest never ran", () => {
    openProject();
    act(() => statusStore.set(status("mixed")));
    render(<VerifyTasks />);
    const text = (label: string) => rows().find((r) => r.textContent!.startsWith(label))!.textContent!;
    expect(text("Lint")).toContain("Warnings");
    expect(text("Lint")).toContain("2026-11-26 10:00");
    expect(text("Simulate")).toContain("Passing");
    expect(text("Tests")).toContain("Not run");
    expect(screen.getByText(/lint ok, 2 warnings; sim passed/)).toBeTruthy();
  });

  it("Run buttons call the app commands of their step", () => {
    openProject();
    render(<VerifyTasks />);
    for (const label of ["Lint", "Simulate", "Tests", "Coverage"]) fireEvent.click(screen.getByRole("button", { name: `Run ${label}` }));
    expect(calls).toEqual(["run.lint", "run.sim", "tests.runAll", "coverage.run"]);
  });

  it("a step with no command in the app is disabled and says how to run it", () => {
    openProject();
    render(<VerifyTasks />);
    for (const [label, cli] of [["Formal", "indie formal"], ["Equivalence", "indie equiv"], ["Gate-level sim", "indie gls"]]) {
      const run = screen.getByRole("button", { name: `Run ${label}` }) as HTMLButtonElement;
      expect(run.disabled).toBe(true);
      const reason = document.getElementById(run.getAttribute("aria-describedby")!)!;
      expect(reason.textContent).toBe(`Run it from the CLI: ${cli}`);
      fireEvent.click(run);
    }
    expect(calls).toEqual([]);
    expect(screen.queryByRole("button", { name: /run all/i })).toBeNull();
  });

  it("disables Run with a reason while no project is open or another run is going", () => {
    render(<VerifyTasks />);
    expect((screen.getByRole("button", { name: "Run Lint" }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByRole("status").textContent).toBe("Open a project first.");
    openProject();
    expect((screen.getByRole("button", { name: "Run Lint" }) as HTMLButtonElement).disabled).toBe(false);
    act(() => runsStore.set((s) => ({ ...s, current: { runId: "r1", op: "sim", cancelling: false } })));
    expect((screen.getByRole("button", { name: "Run Lint" }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByRole("status").textContent).toBe("Another run is in progress.");
  });

  it("selecting a row sets the inspector subject", () => {
    openProject();
    render(<VerifyTasks />);
    const main = screen.getByRole("button", { name: /^Simulate/ });
    expect(main.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(main);
    expect(subjectStore.get()).toEqual({ kind: "check", id: "sim" });
    expect(main.getAttribute("aria-pressed")).toBe("true");
  });

  it("is operated from the keyboard: real buttons, arrow keys move between rows", () => {
    openProject();
    render(<VerifyTasks />);
    const mains = rows().map((r) => within(r).getAllByRole("button")[0]!);
    mains[0]!.focus();
    fireEvent.keyDown(mains[0]!, { key: "ArrowDown" });
    expect(document.activeElement).toBe(mains[1]);
    fireEvent.keyDown(mains[1]!, { key: "ArrowUp" });
    expect(document.activeElement).toBe(mains[0]);
    fireEvent.keyDown(mains[0]!, { key: "ArrowUp" });
    expect(document.activeElement).toBe(mains[0]);
    for (const b of screen.getAllByRole("button")) expect(b.tagName).toBe("BUTTON");
  });
});

// ---- Verify inspector ------------------------------------------------------------------

describe("Verify inspector", () => {
  it("shows an empty state with one next action", () => {
    render(<VerifyInspector />);
    expect(screen.getByText("Nothing selected")).toBeTruthy();
    expect(screen.getAllByRole("button")).toHaveLength(1);
    const picked: string[] = [];
    setApi({ pickDirectory: async (title: string) => (picked.push(title), null) } as unknown as IndieApi);
    fireEvent.click(screen.getByRole("button", { name: "Open project folder" }));
    expect(picked).toHaveLength(1);
    cleanup();
    openProject();
    render(<VerifyInspector />);
    fireEvent.click(screen.getByRole("button", { name: "Run lint" }));
    expect(calls).toEqual(["run.lint"]);
  });

  it("after a passing simulation the next action is a primary Open waveform", () => {
    openProject();
    act(() => runsStore.set((s) => ({ ...s, latest: { sim: record("sim", { artifacts: [`${ROOT}/runs/sim/20261126-100000/waves.vcd`] }) } })));
    render(<VerifyInspector />);
    const open = screen.getByRole("button", { name: "Open waveform" });
    expect(open.className).toContain("ui-btn--primary");
    expect(screen.queryByRole("button", { name: "Run lint" })).toBeNull();
    fireEvent.click(open);
    expect(tabsStore.get().tabs.some((t) => t.kind === "waveform")).toBe(true);
  });

  it("describes the selected test and opens its waveform", () => {
    openProject();
    act(() => testsStore.set((s) => ({ ...s, entries: [entry()] })));
    act(() => selectTest("test_counter.test_reset"));
    render(<VerifyInspector />);
    expect(screen.getByRole("heading", { name: "test_reset" })).toBeTruthy();
    expect(screen.getByText("Failed")).toBeTruthy();
    expect(screen.getByText("assert 3 == 4")).toBeTruthy();
    expect(screen.getByText("tests/test_counter.py:42")).toBeTruthy();
    expect(screen.getByText("7")).toBeTruthy();
    const wave = screen.getByRole("button", { name: "Open waveform" }) as HTMLButtonElement;
    expect(wave.disabled).toBe(true);
    expect(screen.getByText(/No waveform from the last run/)).toBeTruthy();

    act(() => testsStore.set((s) => ({ ...s, lastWaves: { path: `${ROOT}/runs/test/dump.vcd`, ids: null } })));
    expect(wave.disabled).toBe(false);
    fireEvent.click(wave);
    expect(tabsStore.get().tabs.some((t) => t.kind === "waveform")).toBe(true);
  });

  it("describes the selected check: state, last run, finish time and the diagnostics count", () => {
    openProject();
    const diag = (file: string) => ({ severity: "warning" as const, tool: "verilator", message: "w", file, line: 3 });
    act(() => {
      statusStore.set(status("mixed"));
      runsStore.set((s) => ({ ...s, latest: { lint: record("lint", { diagnostics: [diag("rtl/a.v"), diag("rtl/b.v")] }) } }));
      selectCheck("lint");
    });
    render(<VerifyInspector />);
    expect(screen.getByRole("heading", { name: "Lint" })).toBeTruthy();
    const text = document.body.textContent!;
    expect(text).toContain("Warnings");
    expect(text).toContain("lint/20261126-100000");
    expect(text).toContain("2026-11-26 10:00");
    expect(text).toContain("lint summary");
    expect(screen.getByText("Diagnostics").nextElementSibling!.textContent).toBe("2");
    fireEvent.click(screen.getByRole("button", { name: "Open in Messages" }));
    expect(layoutStore.get()).toMatchObject({ bottomPanel: "messages", bottomOpen: true });
  });

  it("describes a selected problem", () => {
    openProject();
    const problem: Problem = { id: "lint:x:0", op: "lint", severity: "error", tool: "verilator", code: "WIDTH", message: "width mismatch", file: "rtl/a.v", line: 9 };
    act(() => selectProblem(problem));
    render(<VerifyInspector />);
    expect(screen.getByText("width mismatch")).toBeTruthy();
    expect(screen.getByText("rtl/a.v:9")).toBeTruthy();
    expect(screen.getByText("verilator WIDTH (lint)")).toBeTruthy();
  });

  it("falls back to the empty state when the selected test is gone", () => {
    openProject();
    act(() => selectTest("nope"));
    render(<VerifyInspector />);
    expect(screen.getByText("Nothing selected")).toBeTruthy();
  });
});

// ---- Design inspector ------------------------------------------------------------------

describe("Design inspector", () => {
  it("offers one next action when no file is open", () => {
    render(<DesignInspector />);
    expect(screen.getByText("No file open")).toBeTruthy();
    expect(screen.getAllByRole("button")).toHaveLength(1);
    cleanup();
    openProject();
    render(<DesignInspector />);
    fireEvent.click(screen.getByRole("button", { name: "Open the project dashboard" }));
    expect(tabsStore.get().tabs.some((t) => t.kind === "home")).toBe(true);
    // The dashboard is in front and the Explorer is already open: nothing to offer, the hint says what to do.
    act(() => layoutStore.set((s) => ({ ...s, leftActivity: "project" })));
    expect(screen.queryByRole("button", { name: "Show the Explorer" })).toBeNull();
    // Explorer hidden: the next step is to show it.
    act(() => layoutStore.set((s) => ({ ...s, leftActivity: null })));
    fireEvent.click(screen.getByRole("button", { name: "Show the Explorer" }));
    expect(layoutStore.get().leftActivity).toBe("project");
  });

  it("shows path, size, module and the problems of the active file only", async () => {
    openProject();
    setApi({ readFile: async () => "module top; endmodule\n" } as unknown as IndieApi);
    await act(() => openFile(`${ROOT}/rtl/top.v`));
    const path = String(tabsStore.get().tabs[0]!.params!["path"]);
    const diag = (file: string, message: string) => ({ severity: "warning" as const, tool: "verilator", message, file, line: 3 });
    act(() => {
      outlineStore.set({ path, items: [{ name: "top", detail: "", kind: 2, line: 1, column: 1, children: [] }], loading: false, note: null });
      runsStore.set((s) => ({ ...s, latest: { lint: record("lint", { diagnostics: [diag("rtl/top.v", "unused signal"), diag("rtl/other.v", "elsewhere")] }) } }));
    });
    render(<DesignInspector />);
    expect(screen.getByRole("heading", { name: "top.v" })).toBeTruthy();
    expect(screen.getByText("rtl/top.v")).toBeTruthy();
    expect(screen.getByText("22 B")).toBeTruthy();
    expect(screen.getByText("Module").nextElementSibling!.textContent).toBe("top");
    expect(screen.getByRole("heading", { name: "Problems in this file (1)" })).toBeTruthy();
    expect(screen.getByRole("button", { name: /unused signal/ })).toBeTruthy();
    expect(screen.queryByText(/elsewhere/)).toBeNull();
  });
});

// ---- what the centre shows -------------------------------------------------------------

describe("entering a stage", () => {
  const file = { id: "file:a", kind: "file", title: "a.v", params: { path: "/proj/a.v", key: "a" } };
  const wave = { id: "wave:x", kind: "waveform", title: "x.vcd", params: { path: "/proj/x.vcd" } };

  it("Design shows the Home dashboard without a file, else the editor", () => {
    enterStage("design");
    expect(tabsStore.get().activeId).toBe("home");
    act(() => tabsStore.set({ tabs: [file, wave], activeId: wave.id, dirty: {} }));
    enterStage("design");
    expect(tabsStore.get().activeId).toBe(file.id);
    act(() => tabsStore.set({ tabs: [{ id: "home", kind: "home", title: "Home" }, file], activeId: "home", dirty: {} }));
    enterStage("design");
    expect(tabsStore.get().activeId).toBe("home");
  });

  it("Verify opens the waveform a run produced the first time, then only focuses an open viewer", () => {
    act(() => tabsStore.set({ tabs: [file], activeId: file.id, dirty: {} }));
    enterStage("verify"); // nothing produced
    expect(tabsStore.get().activeId).toBe(file.id);
    act(() => testsStore.set((s) => ({ ...s, lastWaves: { path: "/proj/runs/dump.vcd", ids: null } })));
    enterStage("verify");
    expect(tabsStore.get().tabs.some((t) => t.kind === "waveform")).toBe(false); // not the first entry any more

    act(() => tabsStore.set({ tabs: [file, wave], activeId: file.id, dirty: {} }));
    enterStage("verify");
    expect(tabsStore.get().activeId).toBe(wave.id);
  });
});

// ---- in the shell ----------------------------------------------------------------------

describe("in the shell", () => {
  it("the contributions name their stage", () => {
    const ours = [...contributions.activities().filter((a) => a.id === "verify-tasks"), ...contributions.inspectors()];
    expect(ours.map((c) => c.stages)).toEqual([["verify"], ["design"], ["verify"]]);
  });

  it("Verify has the tasks browser in its rail and an inspector column", () => {
    openProject();
    render(<Shell />);
    act(() => setStage("verify"));
    fireEvent.click(screen.getByRole("button", { name: "Verify tasks" }));
    expect(screen.getByRole("complementary", { name: "Verify tasks" })).toBeTruthy();
    const inspector = screen.getByRole("complementary", { name: "Inspector" });
    expect(within(inspector).getByText("Nothing selected")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /^Lint/ }));
    expect(within(inspector).getByRole("heading", { name: "Lint" })).toBeTruthy();
    act(() => setStage("design"));
    expect(within(screen.getByRole("complementary", { name: "Inspector" })).getByText("No file open")).toBeTruthy();
  });
});
