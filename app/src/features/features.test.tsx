// Behaviour of the runs, problems and editor-API features against a fake bridge.
// (Monaco itself isn't loaded here; jsdom can't run it.)

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { tabsStore } from "../core/tabs.ts";
import { setApi } from "../ipc/index.ts";
import type { IndieApi, RunRecord } from "../ipc/index.ts";
import { editorErrorStore, getBuffer, openFile, resetEditorState, revealStore, saveFile, syncWithDisk, tabIdFor } from "./editor/api.ts";
import { checkManifest, onManifestChanged, resetManifestWatch } from "./project/manifestWatch.ts";
import { ProblemsPanel } from "./problems/ProblemsPanel.tsx";
import { collectProblems } from "./problems/api.ts";
import { projectStore } from "./project/api.ts";
import { MAX_LINES, addBeforeRunHook, cancelCurrent, flushOutput, handleRunEvent, handleRunFinished, onRunFinished, runsStore, startOp } from "./runs/api.ts";

const ROOT = "C:/proj";

function record(over: Partial<RunRecord> = {}): RunRecord {
  return {
    op: "lint",
    ok: false,
    summary: "1 error",
    run_dir: `${ROOT}/runs/lint/1`,
    started: "2026-11-26T10:00:00+00:00",
    duration_ms: 5,
    commands: [],
    diagnostics: [{ severity: "error", tool: "iverilog", file: `${ROOT}/rtl/counter.v`, line: 12, column: 5, message: "syntax error" }],
    metrics: {},
    artifacts: [],
    ...over,
  };
}

function fakeApi(over: Partial<IndieApi> = {}): IndieApi {
  const unlisten = () => Promise.resolve(() => undefined);
  return {
    openProject: vi.fn(),
    newProject: vi.fn(),
    listTemplates: vi.fn(),
    projectTree: vi.fn(),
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
    onRunEvent: vi.fn(unlisten),
    onRunFinished: vi.fn(unlisten),
    pickDirectory: vi.fn(),
    ...over,
  } as IndieApi;
}

beforeEach(() => {
  projectStore.set({ info: { name: "counter", root: ROOT, top: "counter", backends: [] }, tree: [], loading: false, error: null });
  runsStore.set({ current: null, lines: [], dropped: 0, latest: {}, last: null });
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
  resetEditorState();
});

afterEach(() => {
  cleanup();
  projectStore.set({ info: null, tree: [], loading: false, error: null });
});

describe("runs", () => {
  it("streams events of the current run into the output, ignoring other runs", () => {
    runsStore.set((s) => ({ ...s, current: { runId: "r1", op: "sim", cancelling: false } }));
    handleRunEvent("r1", { event: "command", tool: "vvp", backend: "native", argv: ["vvp", "a.vvp"] });
    handleRunEvent("r1", { event: "line", stream: "stdout", text: "count = 1" });
    handleRunEvent("other", { event: "line", stream: "stdout", text: "ignored" });
    flushOutput();
    expect(runsStore.get().lines.map((l) => [l.kind, l.text])).toEqual([
      ["command", "$ [native] vvp a.vvp"],
      ["stdout", "count = 1"],
    ]);
  });

  it("keeps only the last MAX_LINES lines and counts the dropped ones", () => {
    runsStore.set((s) => ({ ...s, current: { runId: "r1", op: "sim", cancelling: false } }));
    for (let i = 0; i < MAX_LINES + 25; i++) handleRunEvent("r1", { event: "line", stream: "stdout", text: `l${i}` });
    flushOutput();
    const { lines, dropped } = runsStore.get();
    expect(lines).toHaveLength(MAX_LINES);
    expect(dropped).toBe(25);
    expect(lines[0]?.text).toBe("l25");
  });

  it("startOp runs the operation, keeps the record per op and clears current", async () => {
    const rec = record({ op: "sim", ok: true, summary: "PASS", diagnostics: [] });
    const api = fakeApi({
      runOp: vi.fn(async (_op, runId) => {
        handleRunEvent(runId, { event: "line", stream: "stdout", text: "PASS" });
        return rec;
      }),
    });
    setApi(api);
    const order: string[] = [];
    const off = addBeforeRunHook(() => void order.push("hook"));
    await startOp("sim");
    off();
    expect(order).toEqual(["hook"]);
    expect(api.runOp).toHaveBeenCalledWith("sim", expect.stringMatching(/^run-/));
    const s = runsStore.get();
    expect(s.current).toBeNull();
    expect(s.latest["sim"]).toEqual(rec);
    expect(s.last?.record?.summary).toBe("PASS");
    expect(s.lines.map((l) => l.text)).toContain("PASS");
    const texts = s.lines.map((l) => l.text);
    expect(texts).toContain("[indie] sim ok: PASS");
    // The run's output folder is announced after the verdict.
    expect(texts.at(-1)).toMatch(/^\[indie\] (files in|  -> )/);
    expect(texts.indexOf("[indie] sim ok: PASS")).toBeLessThan(texts.length - 1);
  });

  it("an operation that cannot run is reported, not thrown", async () => {
    setApi(fakeApi({ runOp: vi.fn(() => Promise.reject(new Error("no RTL files match"))) }));
    await startOp("lint");
    const s = runsStore.get();
    expect(s.current).toBeNull();
    expect(s.last?.error).toBe("no RTL files match");
    expect(s.lines.at(-1)?.kind).toBe("stderr");
  });

  it("does not start a second run while one is active, and cancel reaches the bridge", async () => {
    let finish: (r: RunRecord) => void = () => undefined;
    const api = fakeApi({ runOp: vi.fn(() => new Promise<RunRecord>((res) => (finish = res))) });
    setApi(api);
    const first = startOp("sim");
    await startOp("lint");
    expect(api.runOp).toHaveBeenCalledTimes(1);
    await vi.waitFor(() => expect(api.runOp).toHaveBeenCalled());
    await cancelCurrent();
    expect(api.cancelOp).toHaveBeenCalledWith(runsStore.get().current?.runId);
    expect(runsStore.get().current?.cancelling).toBe(true);
    finish(record({ op: "sim", commands: [{ tool: "vvp", backend: "native", argv: [], exit_code: null, duration_ms: 1, timed_out: false, cancelled: true }], summary: "cancelled" }));
    await first;
    expect(runsStore.get().lines.map((l) => l.text)).toContain("[indie] sim cancelled: cancelled");
  });

  it("handleRunFinished ignores a run that is not current (idempotent)", () => {
    handleRunFinished({ run_id: "zzz", record: record() });
    expect(runsStore.get().latest).toEqual({});
  });

  it("a step the autopilot ran updates the stages like a run of their own, and leaves the live output alone", () => {
    const seen: string[] = [];
    const off = onRunFinished((r) => seen.push(r.op));
    const before = runsStore.get().lines;
    handleRunFinished({ run_id: "autopilot", record: record({ op: "synth", ok: true, summary: "17 cells" }) });
    off();
    expect(seen).toEqual(["synth"]);
    expect(runsStore.get().latest.synth?.summary).toBe("17 cells");
    expect(runsStore.get().last?.op).toBe("synth");
    expect(runsStore.get().lines).toBe(before);
  });
});

describe("problems", () => {
  it("keeps the latest record per op and sorts errors first", () => {
    const warn = record({ op: "synth", diagnostics: [{ severity: "warning", tool: "yosys", message: "w", file: `${ROOT}/rtl/a.v`, line: 1 }] });
    const problems = collectProblems({ synth: warn, lint: record() });
    expect(problems.map((p) => [p.op, p.severity])).toEqual([
      ["lint", "error"],
      ["synth", "warning"],
    ]);
  });

  it("clicking a problem opens the file at line:column", async () => {
    const api = fakeApi();
    setApi(api);
    runsStore.set((s) => ({ ...s, latest: { lint: record() } }));
    render(<ProblemsPanel />);
    expect(screen.getByText("syntax error")).toBeTruthy();
    expect(screen.getByText("rtl/counter.v:12:5")).toBeTruthy();

    fireEvent.click(screen.getByText("syntax error"));
    await vi.waitFor(() => expect(tabsStore.get().activeId).toBe(tabIdFor("c:/proj/rtl/counter.v")));
    expect(api.readFile).toHaveBeenCalledWith(`${ROOT}/rtl/counter.v`);
    expect(tabsStore.get().tabs[0]).toMatchObject({ kind: "file", title: "counter.v" });
    expect(revealStore.get()).toMatchObject({ key: "c:/proj/rtl/counter.v", line: 12, column: 5 });
  });

  it("a diagnostic without a file is shown but not clickable", () => {
    runsStore.set((s) => ({ ...s, latest: { lint: record({ diagnostics: [{ severity: "note", tool: "iverilog", message: "general note" }] }) } }));
    render(<ProblemsPanel />);
    expect((screen.getByText("general note").closest("button") as HTMLButtonElement).disabled).toBe(true);
  });
});

describe("editor api", () => {
  it("opens relative paths against the project root and reuses an open buffer", async () => {
    const api = fakeApi();
    setApi(api);
    await openFile("rtl/counter.v");
    await openFile("C:\\proj\\rtl\\counter.v", { line: 3 });
    expect(api.readFile).toHaveBeenCalledTimes(1);
    expect(tabsStore.get().tabs).toHaveLength(1);
    expect(getBuffer("c:/proj/rtl/counter.v")?.path).toBe("C:/proj/rtl/counter.v");
    expect(revealStore.get()?.line).toBe(3);
  });

  it("reports a file that cannot be read without opening a tab", async () => {
    setApi(fakeApi({ readFile: vi.fn(() => Promise.reject(new Error("not a UTF-8 text file"))) }));
    await openFile("rtl/blob.bin");
    expect(tabsStore.get().tabs).toHaveLength(0);
  });

  it("saveFile does nothing for a clean file and writes a dirty one", async () => {
    const api = fakeApi();
    setApi(api);
    await openFile("rtl/counter.v");
    const key = "c:/proj/rtl/counter.v";
    await saveFile(key);
    expect(api.writeFile).not.toHaveBeenCalled();

    const buf = getBuffer(key)!;
    let committed = false;
    buf.capture = () => ({ text: "module counter; // edited\n", commit: () => void (committed = true) });
    tabsStore.set((s) => ({ ...s, dirty: { [tabIdFor(key)]: true } }));
    await saveFile(key);
    expect(api.writeFile).toHaveBeenCalledWith("C:/proj/rtl/counter.v", "module counter; // edited\n");
    expect(committed).toBe(true);
  });
});

// The terminal and the app work on the same files: neither may silently undo the other.
describe("files changed in the terminal while open in the app", () => {
  const key = "c:/proj/rtl/counter.v";
  const ORIGINAL = "module counter;\nendmodule\n";
  const FROM_TERMINAL = "module counter; // indie fmt\nendmodule\n";

  function diskApi() {
    let disk = ORIGINAL;
    const api = fakeApi({
      readFile: vi.fn(() => Promise.resolve(disk)),
      writeFile: vi.fn((_p: string, t: string) => {
        disk = t;
        return Promise.resolve();
      }),
    });
    return { api, setDisk: (t: string) => void (disk = t), disk: () => disk };
  }

  it("a tab without unsaved edits takes the new text from disk", async () => {
    const d = diskApi();
    setApi(d.api);
    await openFile("rtl/counter.v");
    d.setDisk(FROM_TERMINAL);
    const replaced: string[] = [];
    expect(await syncWithDisk((_b, t) => void replaced.push(t))).toEqual([key]);
    expect(replaced).toEqual([FROM_TERMINAL]);
    expect(getBuffer(key)!.savedText).toBe(FROM_TERMINAL);
    // Nothing changed since: nothing to do.
    expect(await syncWithDisk(() => void replaced.push("again"))).toEqual([]);
    expect(replaced).toHaveLength(1);
  });

  it("a tab with unsaved edits is not replaced, and its save does not overwrite the terminal's change", async () => {
    const d = diskApi();
    setApi(d.api);
    await openFile("rtl/counter.v");
    getBuffer(key)!.capture = () => ({ text: "module counter; // typed here\nendmodule\n", commit: () => undefined });
    tabsStore.set((s) => ({ ...s, dirty: { [tabIdFor(key)]: true } }));
    d.setDisk(FROM_TERMINAL);
    const replaced: string[] = [];
    await syncWithDisk((_b, t) => void replaced.push(t));
    expect(replaced).toEqual([]);
    expect(editorErrorStore.get()).toMatch(/changed outside the editor/);
    await expect(saveFile(key)).rejects.toThrow(/not saved over that change/);
    expect(d.api.writeFile).not.toHaveBeenCalled();
    expect(d.disk()).toBe(FROM_TERMINAL);
  });

  it("a save is still written when the disk is what the editor last read", async () => {
    const d = diskApi();
    setApi(d.api);
    await openFile("rtl/counter.v");
    getBuffer(key)!.capture = () => ({ text: FROM_TERMINAL, commit: () => undefined });
    tabsStore.set((s) => ({ ...s, dirty: { [tabIdFor(key)]: true } }));
    await saveFile(key);
    expect(d.disk()).toBe(FROM_TERMINAL);
  });

  it("indie.toml changed by the terminal reloads the project and tells every listener; the first read only remembers it", async () => {
    let toml = '[project]\nname = "counter"\n';
    const api = fakeApi({
      readFile: vi.fn(() => Promise.resolve(toml)),
      openProject: vi.fn(() => Promise.resolve({ name: "counter", root: ROOT, top: "counter", backends: [] })),
      projectTree: vi.fn(() => Promise.resolve([])),
    });
    setApi(api);
    resetManifestWatch();
    const heard = vi.fn();
    const off = onManifestChanged(heard);
    expect(await checkManifest()).toBe(false);
    expect(await checkManifest()).toBe(false);
    expect(heard).not.toHaveBeenCalled();
    toml += '\n[pdk]\nname = "gf180mcuD"\n';
    expect(await checkManifest()).toBe(true);
    expect(api.openProject).toHaveBeenCalledWith(ROOT);
    expect(heard).toHaveBeenCalledTimes(1);
    expect(await checkManifest()).toBe(false);
    off();
  });
});
