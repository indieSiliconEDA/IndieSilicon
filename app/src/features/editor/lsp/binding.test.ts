// The Monaco binding against a fake Monaco and a fake slang-server.

import type * as MonacoNs from "monaco-editor/editor/editor.api";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { setLspBridge } from "./bridge.ts";
import { bindMonaco, pathOfModel, uriOfModel } from "./binding.ts";
import type { Binding, SlangProblem } from "./binding.ts";
import { getClient, resetSession, startSession } from "./session.ts";
import { FakeHost, NEVER_CANCELLED, fakeMonaco, flush } from "./testkit.ts";
import type { FakeModel, FakeMonaco } from "./testkit.ts";

const ROOT = "F:/Projects/chip";
const COUNTER = `${ROOT}/rtl/counter.sv`;
const PKG = `${ROOT}/rtl/pkg.sv`;
const uri = (p: string) => p.replace(/^F:/, "file:///f%3A");

let host: FakeHost;
let mon: FakeMonaco;
let binding: Binding;
let problems: SlangProblem[];
let opened: Array<{ path: string; line: number; column: number }>;
let readFile: ReturnType<typeof vi.fn>;

const rng = (l1: number, c1: number, l2: number, c2: number) => ({ start: { line: l1, character: c1 }, end: { line: l2, character: c2 } });

async function ready(): Promise<void> {
  await startSession(ROOT);
  await flush();
}

beforeEach(() => {
  host = new FakeHost();
  setLspBridge(host);
  mon = fakeMonaco();
  problems = [];
  opened = [];
  readFile = vi.fn((p: string) => Promise.resolve(`// ${p}\nmodule other; endmodule\n`));
  binding = bindMonaco({
    monaco: mon.ns,
    readFile: readFile as unknown as (p: string) => Promise<string>,
    openFile: (path, at) => {
      opened.push({ path, ...at });
    },
    setProblems: (p) => {
      problems = p;
    },
  });
});

afterEach(async () => {
  binding.dispose();
  await resetSession();
});

describe("path helpers", () => {
  it("derives the host path and URI of a model", () => {
    const m = mon.addModel(COUNTER, "");
    expect(pathOfModel(m)).toBe(COUNTER);
    expect(uriOfModel(m)).toBe("file:///f%3A/Projects/chip/rtl/counter.sv");
  });
});

describe("document sync", () => {
  it("opens models that exist before and after the client is ready, and ignores other languages", async () => {
    const early = mon.addModel(COUNTER, "module counter; endmodule");
    mon.addModel(`${ROOT}/README.md`, "# hi", "markdown");
    await ready();
    expect(host.sentMethods("textDocument/didOpen")).toHaveLength(1);
    expect(host.sentMethods("textDocument/didOpen")[0]!.params).toMatchObject({
      textDocument: { uri: uri(COUNTER), languageId: "systemverilog", version: 1, text: "module counter; endmodule" },
    });
    const late = mon.addModel(PKG, "package p; endpackage", "systemverilog");
    expect(host.sentMethods("textDocument/didOpen")).toHaveLength(2);
    expect(late.version).toBe(1);
    early.dispose();
    expect(host.sentMethods("textDocument/didClose")).toHaveLength(1);
  });

  it("sends edits as incremental changes with LSP positions and the model version", async () => {
    const m = mon.addModel(COUNTER, "module counter; endmodule");
    await ready();
    m.type([{ range: { startLineNumber: 1, startColumn: 8, endLineNumber: 1, endColumn: 15 }, text: "ctr" }], "module ctr; endmodule");
    const change = host.sentMethods("textDocument/didChange")[0]!;
    expect(change.params).toMatchObject({
      textDocument: { uri: uri(COUNTER), version: 2 },
      contentChanges: [{ range: rng(0, 7, 0, 14), text: "ctr" }],
    });
  });

  it("sends the whole text after a flush (setValue)", async () => {
    const m = mon.addModel(COUNTER, "a");
    await ready();
    m.type([], "brand new", true);
    expect(host.sentMethods("textDocument/didChange")[0]!.params).toMatchObject({ contentChanges: [{ text: "brand new" }] });
  });

  it("re-opens its models when a new client takes over", async () => {
    mon.addModel(COUNTER, "x");
    await ready();
    const first = getClient();
    await startSession(ROOT);
    await flush();
    expect(getClient()).not.toBe(first);
    expect(host.sentMethods("textDocument/didOpen")).toHaveLength(2);
  });
});

describe("diagnostics", () => {
  const publish = (path: string, diagnostics: unknown[]) => host.push({ jsonrpc: "2.0", method: "textDocument/publishDiagnostics", params: { uri: uri(path), diagnostics } });

  it("turns published diagnostics into markers (owner slang) and Problems entries", async () => {
    mon.addModel(COUNTER, "module counter; endmodule");
    await ready();
    publish(COUNTER, [
      { range: rng(4, 8, 4, 22), severity: 1, code: "UnknownMember", source: "slang", message: "undeclared identifier 'undeclared_sig'" },
      { range: rng(0, 0, 0, 0), severity: 2, message: "empty range" },
    ]);
    const markers = mon.markers.get(`slang:/${COUNTER}`)!;
    expect(markers).toHaveLength(2);
    expect(markers[0]).toMatchObject({ severity: 8, startLineNumber: 5, startColumn: 9, endLineNumber: 5, endColumn: 23, source: "slang", code: "UnknownMember" });
    // An empty range is widened so it can be seen.
    expect(markers[1]).toMatchObject({ severity: 4, startColumn: 1, endColumn: 2 });
    expect(problems).toEqual([
      { severity: "error", file: expect.stringMatching(/rtl\/counter\.sv$/), line: 5, column: 9, code: "UnknownMember", message: "undeclared identifier 'undeclared_sig'" },
      { severity: "warning", file: expect.stringMatching(/rtl\/counter\.sv$/), line: 1, column: 1, message: "empty range" },
    ]);
  });

  it("keeps problems for files that are not open and applies markers when they open later", async () => {
    await ready();
    publish(PKG, [{ range: rng(1, 0, 1, 3), severity: 1, message: "bad" }]);
    expect(problems).toHaveLength(1);
    mon.addModel(PKG, "package p;\nxyz\nendpackage");
    expect(mon.markers.get(`slang:/${PKG}`)).toHaveLength(1);
  });

  it("an empty list clears the file's markers and problems", async () => {
    mon.addModel(COUNTER, "x");
    await ready();
    publish(COUNTER, [{ range: rng(0, 0, 0, 1), message: "m" }]);
    publish(COUNTER, []);
    expect(mon.markers.get(`slang:/${COUNTER}`)).toEqual([]);
    expect(problems).toEqual([]);
  });

  it("clears everything when the server goes away", async () => {
    mon.addModel(COUNTER, "x");
    await ready();
    publish(COUNTER, [{ range: rng(0, 0, 0, 1), message: "m" }]);
    host.status("failed", { detail: "gone" });
    expect(problems).toEqual([]);
    expect(mon.markers.get(`slang:/${COUNTER}`)).toEqual([]);
  });

  it("keeps the markers while the server restarts", async () => {
    mon.addModel(COUNTER, "x");
    await ready();
    publish(COUNTER, [{ range: rng(0, 0, 0, 1), message: "m" }]);
    host.status("restarting", { restarts: 1 });
    expect(mon.markers.get(`slang:/${COUNTER}`)).toHaveLength(1);
  });
});

describe("providers", () => {
  const pos = (lineNumber: number, column: number) => ({ lineNumber, column }) as MonacoNs.Position;
  const provider = <T,>(kind: string, lang = "systemverilog"): T => mon.providers[kind]!.find((p) => p.lang === lang)!.provider as T;

  it("registers every provider for both languages", () => {
    for (const kind of ["hover", "definition", "completion", "symbols"]) {
      expect(mon.providers[kind]!.map((p) => p.lang).sort()).toEqual(["systemverilog", "verilog"]);
    }
    expect(mon.opener).not.toBeNull();
  });

  it("hover: asks the server and returns Markdown with the range", async () => {
    const m = mon.addModel(COUNTER, "module counter; endmodule");
    await ready();
    host.handlers.set("textDocument/hover", () => ({ contents: { kind: "markdown", value: "```systemverilog\nmodule counter\n```" }, range: rng(0, 7, 0, 14) }));
    const p = provider<MonacoNs.languages.HoverProvider>("hover");
    const h = (await p.provideHover(m as unknown as MonacoNs.editor.ITextModel, pos(1, 9), NEVER_CANCELLED)) as MonacoNs.languages.Hover;
    expect(host.sentMethods("textDocument/hover")[0]!.params).toMatchObject({ textDocument: { uri: uri(COUNTER) }, position: { line: 0, character: 8 } });
    expect(h.contents[0]).toEqual({ value: "```systemverilog\nmodule counter\n```" });
    expect(h.range).toEqual({ startLineNumber: 1, startColumn: 8, endLineNumber: 1, endColumn: 15 });
  });

  it("hover: nothing without a server, for a restarting one, or for unknown models", async () => {
    const m = mon.addModel(COUNTER, "x");
    const p = provider<MonacoNs.languages.HoverProvider>("hover");
    expect(await p.provideHover(m as unknown as MonacoNs.editor.ITextModel, pos(1, 1), NEVER_CANCELLED)).toBeNull();
    await ready();
    host.handlers.set("textDocument/hover", () => {
      throw { code: -32002, message: "restarting" };
    });
    expect(await p.provideHover(m as unknown as MonacoNs.editor.ITextModel, pos(1, 1), NEVER_CANCELLED)).toBeNull();
    const md = mon.addModel(`${ROOT}/a.md`, "x", "markdown");
    expect(await p.provideHover(md as unknown as MonacoNs.editor.ITextModel, pos(1, 1), NEVER_CANCELLED)).toBeNull();
  });

  it("definition: returns locations in other files and prepares a model for the peek", async () => {
    const m = mon.addModel(COUNTER, "module counter; import pkg::*; endmodule");
    await ready();
    host.handlers.set("textDocument/definition", () => [{ uri: uri(PKG), range: rng(2, 8, 2, 11) }]);
    const p = provider<MonacoNs.languages.DefinitionProvider>("definition");
    const r = (await p.provideDefinition(m as unknown as MonacoNs.editor.ITextModel, pos(1, 25), NEVER_CANCELLED)) as MonacoNs.languages.Location[];
    expect(r).toHaveLength(1);
    expect(r[0]!.uri.path.toLowerCase()).toBe(`/${PKG}`.toLowerCase()); // the server spells the drive letter its own way
    expect(r[0]!.range).toEqual({ startLineNumber: 3, startColumn: 9, endLineNumber: 3, endColumn: 12 });
    expect(readFile.mock.calls[0]![0].toLowerCase()).toBe(PKG.toLowerCase());
    expect(mon.createModelCalls.map((c) => c.toLowerCase())).toEqual([`/${PKG}`.toLowerCase()]);
    // The model it made is synced to the server like any other.
    await flush();
    expect(host.sentMethods("textDocument/didOpen").map((x) => (x.params as { textDocument: { uri: string } }).textDocument.uri)).toContain(uri(PKG));
  });

  it("definition: a target that cannot be read is left to Monaco, a same-file target needs no read", async () => {
    const m = mon.addModel(COUNTER, "x");
    await ready();
    readFile.mockRejectedValueOnce(new Error("outside the project"));
    host.handlers.set("textDocument/definition", () => ({ uri: uri(COUNTER), range: rng(0, 0, 0, 1) }));
    const p = provider<MonacoNs.languages.DefinitionProvider>("definition");
    const same = (await p.provideDefinition(m as unknown as MonacoNs.editor.ITextModel, pos(1, 1), NEVER_CANCELLED)) as MonacoNs.languages.Location[];
    expect(same).toHaveLength(1);
    expect(readFile).not.toHaveBeenCalled();
    host.handlers.set("textDocument/definition", () => [{ targetUri: uri(PKG), targetRange: rng(0, 0, 5, 0), targetSelectionRange: rng(0, 8, 0, 11) }]);
    const other = (await p.provideDefinition(m as unknown as MonacoNs.editor.ITextModel, pos(1, 1), NEVER_CANCELLED)) as MonacoNs.languages.Location[];
    expect(other[0]!.range.startColumn).toBe(9);
    expect(mon.createModelCalls).toEqual([]);
  });

  it("completion: converts items, snippets, kinds and edits", async () => {
    const m = mon.addModel(COUNTER, "assign x = co");
    await ready();
    host.handlers.set("textDocument/completion", () => ({
      isIncomplete: true,
      items: [
        { label: "count", kind: 6, detail: "logic [7:0]", documentation: { kind: "markdown", value: "the **counter**" }, sortText: "0001" },
        { label: "always_ff", kind: 15, insertText: "always_ff @(posedge ${1:clk}) begin\n$0\nend", insertTextFormat: 2 },
        { label: { label: "counter", description: "module" }, kind: 9, textEdit: { range: rng(0, 11, 0, 13), newText: "counter" } },
        { label: "mystery", kind: 99 },
      ],
    }));
    const p = provider<MonacoNs.languages.CompletionItemProvider>("completion");
    expect(p.triggerCharacters).toContain(".");
    const list = (await p.provideCompletionItems(m as unknown as MonacoNs.editor.ITextModel, pos(1, 14), { triggerKind: 0 } as MonacoNs.languages.CompletionContext, NEVER_CANCELLED)) as MonacoNs.languages.CompletionList;
    expect(list.incomplete).toBe(true);
    const [count, snippet, edit, mystery] = list.suggestions as unknown as Array<Record<string, unknown>>;
    expect(count).toMatchObject({ label: "count", kind: 4, detail: "logic [7:0]", documentation: { value: "the **counter**" }, sortText: "0001", insertText: "count" });
    expect(count!["range"]).toMatchObject({ startLineNumber: 1, endLineNumber: 1, endColumn: 14 });
    expect(snippet).toMatchObject({ kind: 27, insertTextRules: 4, insertText: "always_ff @(posedge ${1:clk}) begin\n$0\nend" });
    expect(edit).toMatchObject({ label: { label: "counter", description: "module" }, kind: 8, insertText: "counter", range: { startLineNumber: 1, startColumn: 12, endColumn: 14 } });
    expect(mystery).toMatchObject({ kind: 18 }); // unknown kinds fall back to Text
  });

  it("completion: tells the server which trigger character was typed", async () => {
    const m = mon.addModel(COUNTER, "u.");
    await ready();
    host.handlers.set("textDocument/completion", () => []);
    const p = provider<MonacoNs.languages.CompletionItemProvider>("completion");
    await p.provideCompletionItems(m as unknown as MonacoNs.editor.ITextModel, pos(1, 3), { triggerKind: 1, triggerCharacter: "." } as MonacoNs.languages.CompletionContext, NEVER_CANCELLED);
    expect(host.sentMethods("textDocument/completion")[0]!.params).toMatchObject({ context: { triggerKind: 2, triggerCharacter: "." } });
  });

  it("a cancelled request sends $/cancelRequest and yields nothing", async () => {
    const m = mon.addModel(COUNTER, "x");
    await ready();
    host.handlers.set("textDocument/hover", () => new Promise(() => undefined));
    let cancel: () => void = () => undefined;
    const token = { isCancellationRequested: false, onCancellationRequested: (cb: () => void) => ((cancel = cb), { dispose() {} }) } as unknown as MonacoNs.CancellationToken;
    const p = provider<MonacoNs.languages.HoverProvider>("hover");
    const result = p.provideHover(m as unknown as MonacoNs.editor.ITextModel, pos(1, 1), token);
    await flush();
    cancel();
    expect(await result).toBeNull();
    expect(host.sentMethods("$/cancelRequest")).toHaveLength(1);
  });

  it("symbols: nested symbols become Monaco symbols with zero-based kinds", async () => {
    const m = mon.addModel(COUNTER, "x");
    await ready();
    host.handlers.set("textDocument/documentSymbol", () => [
      { name: "counter", kind: 2, range: rng(0, 0, 9, 9), selectionRange: rng(0, 7, 0, 14), children: [{ name: "count", kind: 13, range: rng(1, 0, 1, 20), selectionRange: rng(1, 14, 1, 19) }] },
    ]);
    const p = provider<MonacoNs.languages.DocumentSymbolProvider>("symbols");
    const r = (await p.provideDocumentSymbols(m as unknown as MonacoNs.editor.ITextModel, NEVER_CANCELLED)) as MonacoNs.languages.DocumentSymbol[];
    expect(r[0]).toMatchObject({ name: "counter", kind: 1, selectionRange: { startLineNumber: 1, startColumn: 8 } });
    expect(r[0]!.children![0]).toMatchObject({ name: "count", kind: 12 });
  });
});

describe("go to definition across files", () => {
  const editorOn = (m: FakeModel) => ({ getModel: () => m }) as unknown;

  it("opens other files in a tab at the target position", () => {
    const m = mon.addModel(COUNTER, "x");
    const handled = mon.opener!.openCodeEditor(editorOn(m), mon.ns.Uri.file(PKG), { startLineNumber: 3, startColumn: 9, endLineNumber: 3, endColumn: 12 });
    expect(handled).toBe(true);
    expect(opened).toEqual([{ path: PKG, line: 3, column: 9 }]);
  });

  it("accepts a plain position, and leaves same-file jumps to Monaco", () => {
    const m = mon.addModel(COUNTER, "x");
    expect(mon.opener!.openCodeEditor(editorOn(m), mon.ns.Uri.file(PKG), { lineNumber: 7, column: 2 })).toBe(true);
    expect(opened[0]).toEqual({ path: PKG, line: 7, column: 2 });
    expect(mon.opener!.openCodeEditor(editorOn(m), mon.ns.Uri.file(COUNTER), { lineNumber: 1, column: 1 })).toBe(false);
    expect(opened).toHaveLength(1);
  });
});

describe("dispose", () => {
  it("clears markers and problems and stops syncing", async () => {
    const m = mon.addModel(COUNTER, "x");
    await ready();
    host.push({ jsonrpc: "2.0", method: "textDocument/publishDiagnostics", params: { uri: uri(COUNTER), diagnostics: [{ range: rng(0, 0, 0, 1), message: "m" }] } });
    binding.dispose();
    expect(problems).toEqual([]);
    expect(mon.markers.get(`slang:/${COUNTER}`)).toEqual([]);
    m.type([{ range: { startLineNumber: 1, startColumn: 1, endLineNumber: 1, endColumn: 1 }, text: "y" }], "yx");
    expect(host.sentMethods("textDocument/didChange")).toHaveLength(0);
  });
});
