// Bridge parsing, status text, the outline and the shared hooks (before-save, live problems).

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { tabsStore } from "../../../core/tabs.ts";
import { setApi } from "../../../ipc/index.ts";
import type { IndieApi } from "../../../ipc/index.ts";
import { collectProblems, getProblems, setLiveProblems } from "../../problems/api.ts";
import { projectStore } from "../../project/api.ts";
import { runsStore } from "../../runs/api.ts";
import { addBeforeSaveHook, openFile, resetEditorState, saveFile, tabIdFor, getBuffer } from "../api.ts";
import { parseFormatOutcome, parseMessageEvent, parseStart, parseStatusEvent, setLspBridge } from "./bridge.ts";
import { activeHdlPath, outlineStore, refreshOutline } from "./outline.ts";
import { OutlineView } from "./OutlineView.tsx";
import { getClient, resetSession, startSession } from "./session.ts";
import type { LspState } from "./session.ts";
import { FormatStatus, LspStatus } from "./status.tsx";
import { describeState } from "./statusText.ts";
import { FakeHost, flush } from "./testkit.ts";
import { formatStore } from "./format.ts";

afterEach(cleanup);

describe("bridge payloads", () => {
  it("parses what Rust sends and rejects what it should not", () => {
    expect(parseStart({ session: 2, backend: "wsl:Ubuntu" })).toEqual({ session: 2, backend: "wsl:Ubuntu" });
    expect(() => parseStart({ session: "2", backend: "x" })).toThrow(/session/);
    expect(parseMessageEvent({ session: 1, message: { jsonrpc: "2.0", method: "x" } }).message.method).toBe("x");
    expect(() => parseMessageEvent({ session: 1, message: 3 })).toThrow();
    expect(parseStatusEvent({ session: 1, state: "failed", detail: "boom", restarts: 3, log: ["a", 2, "b"] })).toEqual({ session: 1, state: "failed", detail: "boom", restarts: 3, log: ["a", "b"] });
    expect(parseStatusEvent({ session: 1, state: "running", restarts: 0, log: [] }).detail).toBeUndefined();
    expect(() => parseStatusEvent({ session: 1, state: "sleeping", restarts: 0, log: [] })).toThrow(/sleeping/);
    expect(parseFormatOutcome({ text: null, problems: [{ line: 3, column: 4, message: "bad" }, { message: "x" }] })).toEqual({ text: null, problems: [{ line: 3, column: 4, message: "bad" }, { message: "x" }] });
    expect(() => parseFormatOutcome({ text: 5, problems: [] })).toThrow();
  });
});

describe("status text", () => {
  const base: LspState = { phase: "running", message: null, restarts: 0, backend: "native", log: [] };
  it("covers every phase", () => {
    expect(describeState({ ...base, phase: "off" }).text).toBe("");
    expect(describeState({ ...base, phase: "starting" }).text).toBe("slang: starting");
    expect(describeState(base)).toMatchObject({ text: "slang: ok", tone: "ok", retry: false });
    expect(describeState({ ...base, restarts: 2 }).text).toBe("slang: ok (restarted 2x)");
    expect(describeState({ ...base, phase: "restarting" })).toMatchObject({ tone: "warn", retry: false });
    const failed = describeState({ ...base, phase: "failed", message: "crashed", log: ["segfault"] });
    expect(failed).toMatchObject({ tone: "bad", retry: true });
    expect(failed.title).toContain("segfault");
    expect(describeState({ ...base, phase: "unavailable", message: "not found" }).title).toContain("not found");
    // slang is optional: a warning that says what is lost, not a red failure.
    expect(describeState({ ...base, phase: "unavailable" })).toMatchObject({ tone: "warn", text: "slang: unavailable (no live diagnostics)" });
  });

  it("the status item retries a stopped server when clicked", async () => {
    const host = new FakeHost();
    setLspBridge(host);
    host.startError = "slang-server not found";
    await startSession("C:/p");
    render(<LspStatus />);
    const btn = screen.getByRole("button", { name: /slang: unavailable/ });
    host.startError = null;
    fireEvent.click(btn);
    await flush(20);
    expect(host.sessions).toBe(1);
    await resetSession();
  });

  it("the format item toggles the setting and shows why the last format failed", () => {
    formatStore.set({ onSave: false, lastError: null });
    render(<FormatStatus />);
    fireEvent.click(screen.getByRole("button", { name: /format on save: off/ }));
    expect(formatStore.get().onSave).toBe(true);
    formatStore.set({ onSave: true, lastError: "Not formatted: syntax error at 1:2" });
    cleanup();
    render(<FormatStatus />);
    expect(screen.getByRole("button").getAttribute("title")).toContain("syntax error");
    formatStore.set({ onSave: false, lastError: null });
  });
});

describe("outline", () => {
  const ROOT = "C:/proj";
  let host: FakeHost;
  let readFile: ReturnType<typeof vi.fn>;

  beforeEach(async () => {
    host = new FakeHost();
    setLspBridge(host);
    readFile = vi.fn(() => Promise.resolve("module counter;\nendmodule\n"));
    setApi({ readFile, writeFile: vi.fn(() => Promise.resolve()) } as unknown as IndieApi);
    projectStore.set({ info: { name: "p", root: ROOT, top: "counter", backends: [] }, tree: [], loading: false, error: null });
    tabsStore.set({ tabs: [], activeId: null, dirty: {} });
    resetEditorState();
    outlineStore.set({ path: null, items: [], loading: false, note: null });
    host.handlers.set("textDocument/documentSymbol", () => [
      { name: "counter", kind: 2, range: { start: { line: 0, character: 0 }, end: { line: 1, character: 9 } }, selectionRange: { start: { line: 0, character: 7 }, end: { line: 0, character: 14 } }, children: [{ name: "count", kind: 13, range: { start: { line: 0, character: 0 }, end: { line: 0, character: 3 } }, selectionRange: { start: { line: 0, character: 1 }, end: { line: 0, character: 3 } } }] },
    ]);
    await startSession(ROOT);
  });

  afterEach(async () => {
    await resetSession();
  });

  it("follows the active Verilog file and ignores other tabs", async () => {
    expect(activeHdlPath()).toBeNull();
    await openFile(`${ROOT}/rtl/counter.sv`);
    expect(activeHdlPath()).toBe(`${ROOT}/rtl/counter.sv`);
    await refreshOutline();
    expect(outlineStore.get().items.map((i) => i.name)).toEqual(["counter"]);
    expect(host.sentMethods("textDocument/documentSymbol")[0]!.params).toMatchObject({ textDocument: { uri: "file:///c%3A/proj/rtl/counter.sv" } });
    await openFile(`${ROOT}/notes.txt`);
    await refreshOutline();
    expect(outlineStore.get()).toMatchObject({ path: null, items: [] });
  });

  it("renders symbols and opens the file at the symbol when one is clicked", async () => {
    await openFile(`${ROOT}/rtl/counter.sv`);
    await refreshOutline();
    render(<OutlineView />);
    expect(screen.getByText("counter")).toBeTruthy();
    fireEvent.click(screen.getByText("count"));
    await flush(20);
    // The tab for the file is still the active one, and the cursor target went to the reveal store.
    expect(tabsStore.get().activeId).toBe(tabIdFor("c:/proj/rtl/counter.sv"));
  });

  it("explains itself when there is no server or no Verilog file", async () => {
    render(<OutlineView />);
    expect(screen.getByText(/Open a Verilog or SystemVerilog file/)).toBeTruthy();
    cleanup();
    await openFile(`${ROOT}/rtl/counter.sv`);
    await resetSession();
    expect(getClient()).toBeNull();
    await refreshOutline();
    render(<OutlineView />);
    expect(screen.getByText(/language server is not running/)).toBeTruthy();
  });
});

describe("hooks in shared code", () => {
  beforeEach(() => {
    projectStore.set({ info: { name: "p", root: "C:/proj", top: "t", backends: [] }, tree: [], loading: false, error: null });
    tabsStore.set({ tabs: [], activeId: null, dirty: {} });
    resetEditorState();
  });

  it("before-save hooks run before the write, and a throwing hook does not block it", async () => {
    const writeFile = vi.fn(() => Promise.resolve());
    setApi({ readFile: vi.fn(() => Promise.resolve("a")), writeFile } as unknown as IndieApi);
    await openFile("C:/proj/rtl/a.sv");
    const key = "c:/proj/rtl/a.sv";
    const buf = getBuffer(key)!;
    // A stand-in for the Monaco model: the text the hook "formats" is what gets written.
    let text = "a";
    buf.capture = () => ({ text, commit: () => undefined });
    const order: string[] = [];
    const off1 = addBeforeSaveHook(() => {
      order.push("hook");
      text = "formatted";
    });
    const off2 = addBeforeSaveHook(() => {
      throw new Error("hook broke");
    });
    writeFile.mockImplementation(() => {
      order.push("write");
      return Promise.resolve();
    });
    await saveFile(key);
    expect(order).toEqual(["hook", "write"]);
    expect(writeFile).toHaveBeenCalledWith("C:/proj/rtl/a.sv", "formatted");
    off1();
    off2();
  });

  it("live problems appear next to run problems and are not run problems", () => {
    runsStore.set({ current: null, lines: [], dropped: 0, latest: {}, last: null });
    setLiveProblems("lsp", [{ severity: "error", tool: "slang", file: "C:/proj/rtl/a.sv", line: 3, column: 4, message: "undeclared" }]);
    const problems = getProblems();
    expect(problems).toHaveLength(1);
    expect(problems[0]).toMatchObject({ op: "lsp", tool: "slang", line: 3 });
    expect(collectProblems({}, {})).toEqual([]);
    setLiveProblems("lsp", []);
    expect(getProblems()).toEqual([]);
  });
});
