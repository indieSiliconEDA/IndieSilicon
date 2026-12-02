// An applied edit must reach an open editor tab as one undoable edit that counts as saved.
// Monaco is replaced by a tiny fake model.

import { beforeEach, describe, expect, it, vi } from "vitest";

const model = {
  getFullModelRange: () => ({ startLineNumber: 1, startColumn: 1, endLineNumber: 9, endColumn: 1 }),
  pushEditOperations: vi.fn(),
};
vi.mock("../editor/api.ts", () => ({ getBuffer: vi.fn() }));
const getModel = vi.fn((_uri: unknown) => model as typeof model | null);

vi.mock("monaco-editor/editor/editor.api", () => ({
  editor: { getModel: (uri: unknown) => getModel(uri) },
  Uri: { file: (p: string) => ({ file: p }) },
}));

import { pathKey } from "../../core/paths.ts";
import { getBuffer } from "../editor/api.ts";
import { projectStore } from "../project/api.ts";
import { refreshOpenFile } from "./editorRefresh.ts";

const ROOT = "C:/proj";

function openBuffer(commit = vi.fn()) {
  const path = `${ROOT}/rtl/counter.v`;
  const key = pathKey(path);
  const buf = { key, path, savedText: "old", capture: vi.fn(() => ({ text: "new", commit })) };
  vi.mocked(getBuffer).mockImplementation((k: string) => (k === key ? buf : undefined));
  return { buf, commit };
}

beforeEach(() => {
  vi.mocked(getBuffer).mockReset();
  model.pushEditOperations.mockClear();
  getModel.mockClear();
  projectStore.set({ info: { name: "p", root: ROOT, top: "t", backends: [] }, tree: [], loading: false, error: null });
});

describe("refreshOpenFile", () => {
  it("does nothing for a file that is not open", () => {
    refreshOpenFile("rtl/other.v", "x");
    expect(model.pushEditOperations).not.toHaveBeenCalled();
  });

  it("replaces the model text as one edit and marks that version saved", () => {
    const { buf, commit } = openBuffer();
    refreshOpenFile("rtl/counter.v", "count + 1'b1\n");
    expect(getModel).toHaveBeenCalledWith({ file: buf.path });
    expect(model.pushEditOperations).toHaveBeenCalledWith([], [{ range: model.getFullModelRange(), text: "count + 1'b1\n" }], expect.any(Function));
    expect(buf.capture).toHaveBeenCalled();
    expect(commit).toHaveBeenCalled();
    expect(buf.savedText).toBe("count + 1'b1\n");
  });

  it("updates the saved text of a tab whose editor was never shown", () => {
    const { buf } = openBuffer();
    getModel.mockReturnValueOnce(null);
    refreshOpenFile("rtl/counter.v", "fresh");
    expect(model.pushEditOperations).not.toHaveBeenCalled();
    expect(buf.savedText).toBe("fresh");
  });
});
