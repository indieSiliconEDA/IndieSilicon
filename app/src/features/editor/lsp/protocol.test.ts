import { describe, expect, it } from "vitest";

import {
  flattenLocations,
  hoverMarkdown,
  minimalEdit,
  pathToUri,
  severityOf,
  syncKind,
  toLspChanges,
  toLspPosition,
  toLspRange,
  toMonacoRange,
  toOutline,
  uriToPath,
} from "./protocol.ts";

describe("positions", () => {
  it("converts between Monaco (1-based) and LSP (0-based)", () => {
    expect(toLspPosition({ lineNumber: 3, column: 5 })).toEqual({ line: 2, character: 4 });
    const r = { startLineNumber: 1, startColumn: 1, endLineNumber: 2, endColumn: 9 };
    expect(toMonacoRange(toLspRange(r))).toEqual(r);
  });
});

describe("file URIs", () => {
  it("spells Windows paths like VS Code and reads every spelling back", () => {
    const uri = pathToUri("F:/Projects/my chip/rtl/a b.sv");
    expect(uri).toBe("file:///f%3A/Projects/my%20chip/rtl/a%20b.sv");
    expect(uriToPath(uri)).toBe("f:/Projects/my chip/rtl/a b.sv");
    expect(uriToPath("file:///F:/Projects/my chip/rtl/a b.sv")).toBe("F:/Projects/my chip/rtl/a b.sv");
    expect(uriToPath("file:///c%3A/x/y.v")).toBe("c:/x/y.v");
  });

  it("accepts backslashes", () => {
    expect(pathToUri("C:\\Users\\me\\x.v")).toBe("file:///c%3A/Users/me/x.v");
  });

  it("handles POSIX and UNC paths", () => {
    expect(pathToUri("/home/me/a#b.sv")).toBe("file:///home/me/a%23b.sv");
    expect(uriToPath("file:///home/me/a%23b.sv")).toBe("/home/me/a#b.sv");
    expect(uriToPath(pathToUri("//wsl.localhost/Ubuntu/home/x.sv"))).toBe("//wsl.localhost/Ubuntu/home/x.sv");
    // A project on a distro's disk, as the backend reports its root (\\?\UNC\...): the host is wsl.localhost, not "?".
    expect(pathToUri("\\\\?\\UNC\\wsl.localhost\\engine\\home\\me\\p")).toBe("file://wsl.localhost/engine/home/me/p");
    expect(pathToUri("\\\\?\\C:\\x\\a.v")).toBe("file:///c%3A/x/a.v");
  });

  it("returns null for other schemes", () => {
    expect(uriToPath("untitled:Untitled-1")).toBeNull();
    expect(uriToPath("https://example.com/a.sv")).toBeNull();
  });

  it("survives a broken percent escape", () => {
    expect(uriToPath("file:///a/100%.sv")).toBe("/a/100%.sv");
  });
});

describe("diagnostics", () => {
  it("maps LSP severities, a missing one meaning error", () => {
    const d = (severity?: number) => ({ range: toLspRange({ startLineNumber: 1, startColumn: 1, endLineNumber: 1, endColumn: 2 }), message: "m", ...(severity ? { severity } : {}) });
    expect(severityOf(d())).toBe("error");
    expect(severityOf(d(1))).toBe("error");
    expect(severityOf(d(2))).toBe("warning");
    expect(severityOf(d(3))).toBe("note");
    expect(severityOf(d(4))).toBe("note");
  });
});

describe("hover", () => {
  it("accepts every shape of hover contents", () => {
    expect(hoverMarkdown({ kind: "markdown", value: "**x**" })).toEqual([{ value: "**x**" }]);
    expect(hoverMarkdown("plain")).toEqual([{ value: "plain" }]);
    expect(hoverMarkdown({ language: "systemverilog", value: "logic [7:0] count" })).toEqual([{ value: "```systemverilog\nlogic [7:0] count\n```" }]);
    expect(hoverMarkdown(["a", { language: "v", value: "b" }])).toHaveLength(2);
  });

  it("drops empty pieces and escapes plain text so it cannot become markup", () => {
    expect(hoverMarkdown(["", "  "])).toEqual([]);
    expect(hoverMarkdown({ kind: "plaintext", value: "a_b *c*" })).toEqual([{ value: "a\\_b \\*c\\*" }]);
  });
});

describe("definitions", () => {
  const range = { start: { line: 1, character: 2 }, end: { line: 1, character: 5 } };
  it("flattens a location, a list and location links", () => {
    expect(flattenLocations({ uri: "file:///a", range })).toEqual([{ uri: "file:///a", range }]);
    expect(flattenLocations([{ uri: "file:///a", range }])).toHaveLength(1);
    expect(flattenLocations([{ targetUri: "file:///b", targetRange: range, targetSelectionRange: range }])).toEqual([{ uri: "file:///b", range }]);
    expect(flattenLocations(null)).toEqual([]);
  });
});

describe("sync", () => {
  it("reads the sync kind from either capability shape", () => {
    expect(syncKind({ textDocumentSync: 2 })).toBe(2);
    expect(syncKind({ textDocumentSync: { openClose: true, change: 1 } })).toBe(1);
    expect(syncKind({ textDocumentSync: { openClose: true } })).toBe(0);
    expect(syncKind(null)).toBe(0);
  });

  it("sends a flush as the whole text and edits as ranges", () => {
    const change = { range: { startLineNumber: 2, startColumn: 3, endLineNumber: 2, endColumn: 3 }, text: "x" };
    expect(toLspChanges([change], false, () => "full")).toEqual([{ range: { start: { line: 1, character: 2 }, end: { line: 1, character: 2 } }, text: "x" }]);
    expect(toLspChanges([change], true, () => "full")).toEqual([{ text: "full" }]);
  });
});

describe("outline", () => {
  const r = (line: number) => ({ start: { line, character: 0 }, end: { line: line + 3, character: 0 } });
  it("builds a tree from nested symbols with 1-based positions", () => {
    const tree = toOutline([{ name: "counter", kind: 2, range: r(0), selectionRange: { start: { line: 0, character: 7 }, end: { line: 0, character: 14 } }, children: [{ name: "count", kind: 13, range: r(1), selectionRange: r(1) }] }]);
    expect(tree[0]).toMatchObject({ name: "counter", line: 1, column: 8 });
    expect(tree[0]!.children[0]).toMatchObject({ name: "count", line: 2, column: 1 });
  });

  it("nests flat symbol information under its container", () => {
    const loc = (line: number) => ({ uri: "file:///a", range: r(line) });
    const tree = toOutline([
      { name: "counter", kind: 2, location: loc(0) },
      { name: "count", kind: 13, location: loc(2), containerName: "counter" },
    ]);
    expect(tree).toHaveLength(1);
    expect(tree[0]!.children.map((c) => c.name)).toEqual(["count"]);
    expect(toOutline(null)).toEqual([]);
  });
});

describe("minimalEdit", () => {
  const apply = (text: string, e: NonNullable<ReturnType<typeof minimalEdit>>) => {
    const lines = text.split("\n");
    const off = (p: { line: number; character: number }) => lines.slice(0, p.line).reduce((n, l) => n + l.length + 1, 0) + p.character;
    return text.slice(0, off(e.range.start)) + e.newText + text.slice(off(e.range.end));
  };

  it("is null for equal text", () => {
    expect(minimalEdit("a\nb", "a\nb")).toBeNull();
  });

  it.each([
    ["module m;\nendmodule\n", "module m;\n  wire a;\nendmodule\n"],
    ["a  b\nc\n", "a b\nc\n"],
    ["x", ""],
    ["", "new\ntext"],
    ["line1\nline2\nline3\n", "line1\nLINE2\nline3\n"],
    ["a😀b", "a😁b"],
  ])("changes only what differs (%j)", (a, b) => {
    const e = minimalEdit(a, b)!;
    expect(apply(a, e)).toBe(b);
  });

  it("keeps a small edit small", () => {
    const old = Array.from({ length: 2000 }, (_, i) => `assign w${i} = a${i};`).join("\n");
    const next = old.replace("assign w1000 = a1000;", "assign w1000  =  a1000;");
    const e = minimalEdit(old, next)!;
    expect(e.range.start.line).toBe(1000);
    expect(e.range.end.line).toBe(1000);
    expect(e.newText.length).toBeLessThan(30);
  });
});
