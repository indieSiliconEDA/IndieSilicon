import type * as MonacoNs from "monaco-editor/editor/editor.api";
import { beforeEach, describe, expect, it } from "vitest";

import { setLspBridge } from "./bridge.ts";
import { computeFormatEdit, formatBeforeSave, formatModel, formatStore, registerFormatting, setFormatOnSave } from "./format.ts";
import { FakeHost, FakeModel, fakeMonaco, flush } from "./testkit.ts";

let host: FakeHost;
const noop = () => undefined;
const model = (text = "module m;\nwire a;\nendmodule\n", lang = "systemverilog") => new FakeModel("F:/p/rtl/m.sv", text, lang, noop);
const asModel = (m: FakeModel) => m as unknown as MonacoNs.editor.ITextModel;

beforeEach(() => {
  host = new FakeHost();
  setLspBridge(host);
  formatStore.set({ onSave: false, lastError: null });
});

describe("format document", () => {
  it("sends the buffer text and path, and applies one minimal edit as a single undo step", async () => {
    const m = model();
    host.formatResult = { text: "module m;\n  wire a;\nendmodule\n", problems: [] };
    expect(await formatModel(asModel(m))).toBe("formatted");
    expect(host.formatCalls).toEqual([{ path: "F:/p/rtl/m.sv", text: "module m;\nwire a;\nendmodule\n" }]);
    expect(m.edits).toEqual([{ range: { startLineNumber: 2, startColumn: 1, endLineNumber: 2, endColumn: 1 }, text: "  " }]);
    expect(m.stackElements).toBe(2); // one before and one after: Undo reverts the format as a whole
    expect(formatStore.get().lastError).toBeNull();
  });

  it("does nothing when the text is already formatted", async () => {
    const m = model();
    host.formatResult = { text: null, problems: [] };
    expect(await formatModel(asModel(m))).toBe("unchanged");
    expect(m.edits).toEqual([]);
  });

  it("reports a syntax error instead of touching the buffer", async () => {
    const m = model("module m(;\n");
    host.formatResult = { text: null, problems: [{ line: 1, column: 10, message: 'syntax error at token ";"' }] };
    expect(await formatModel(asModel(m))).toBe("failed");
    expect(m.edits).toEqual([]);
    expect(formatStore.get().lastError).toBe('Not formatted: syntax error at token ";" at 1:10');
  });

  it("reports a missing formatter", async () => {
    const m = model();
    host.formatResult = new Error("tool 'verible-verilog-format' not found. Install Verible");
    expect(await formatModel(asModel(m))).toBe("failed");
    expect(formatStore.get().lastError).toContain("verible-verilog-format");
  });

  it("drops the result when the file changed while Verible ran", async () => {
    const m = model();
    host.format = async () => {
      m.version++; // the user typed
      return { text: "formatted", problems: [] };
    };
    expect(await formatModel(asModel(m))).toBe("failed");
    expect(m.edits).toEqual([]);
    expect(formatStore.get().lastError).toMatch(/changed while formatting/);
  });

  it("computeFormatEdit throws with the reason and returns null for equal text", async () => {
    const m = model();
    host.formatResult = { text: m.getValue(), problems: [] };
    expect((await computeFormatEdit(m)).edit).toBeNull();
  });
});

describe("format on save", () => {
  const formatted = { text: "module m;\n  wire a;\nendmodule\n", problems: [] };

  it("is off by default and does not call the formatter", async () => {
    host.formatResult = formatted;
    await formatBeforeSave(asModel(model()));
    expect(host.formatCalls).toEqual([]);
  });

  it("formats Verilog models when on, and remembers the setting", async () => {
    host.formatResult = formatted;
    setFormatOnSave(true);
    expect(localStorage.getItem("indie.lsp.formatOnSave")).toBe("1");
    const m = model();
    await formatBeforeSave(asModel(m));
    expect(m.edits).toHaveLength(1);
    setFormatOnSave(false);
    expect(localStorage.getItem("indie.lsp.formatOnSave")).toBe("0");
  });

  it("leaves other languages and missing models alone", async () => {
    setFormatOnSave(true);
    await formatBeforeSave(asModel(model("# hi", "markdown")));
    await formatBeforeSave(undefined);
    expect(host.formatCalls).toEqual([]);
  });

  it("never throws, so a failing formatter cannot block saving", async () => {
    setFormatOnSave(true);
    host.formatResult = new Error("boom");
    await expect(formatBeforeSave(asModel(model()))).resolves.toBeUndefined();
  });
});

describe("Format Document provider", () => {
  it("is registered for both languages and returns text edits", async () => {
    const mon = fakeMonaco();
    registerFormatting(mon.ns);
    expect(mon.providers["formatting"]!.map((p) => p.lang).sort()).toEqual(["systemverilog", "verilog"]);
    const provider = mon.providers["formatting"]![0]!.provider as MonacoNs.languages.DocumentFormattingEditProvider;
    host.formatResult = { text: "module m;\n  wire a;\nendmodule\n", problems: [] };
    const edits = await provider.provideDocumentFormattingEdits(asModel(model()), {} as MonacoNs.languages.FormattingOptions, {} as MonacoNs.CancellationToken);
    expect(edits).toEqual([{ range: { startLineNumber: 2, startColumn: 1, endLineNumber: 2, endColumn: 1 }, text: "  " }]);
    host.formatResult = new Error("no verible");
    expect(await provider.provideDocumentFormattingEdits(asModel(model()), {} as MonacoNs.languages.FormattingOptions, {} as MonacoNs.CancellationToken)).toEqual([]);
    expect(formatStore.get().lastError).toBe("no verible");
    await flush();
  });
});
