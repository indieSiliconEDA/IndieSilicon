// Coverage marks in the text editor: a coloured bar next to the line numbers (green = hit,
// red = never hit) and a faint tint on missed lines. Same approach as the waveform feature's
// "Add to waveform": Monaco's global `onDidCreateEditor` attaches to every editor, so the editor
// feature (2A's) needs no change. Monaco is imported lazily so that tests never load it.

import type { editor } from "monaco-editor/editor/editor.api";

import { fileCoverage, subscribeCoverage } from "./api.ts";
import { marksFor } from "./decorations.ts";

/** CSS classes of the marks (defined in coverage.css). */
export const HIT_CLASS = "cov-gutter cov-gutter--hit";
export const MISS_CLASS = "cov-gutter cov-gutter--miss";
export const MISS_LINE_CLASS = "cov-line--miss";

/** Adds coverage decorations to existing and future editors. Returns a cleanup. */
export async function installGutter(): Promise<() => void> {
  const monaco = await import("monaco-editor/editor/editor.api");
  const cleanups = new Map<editor.ICodeEditor, () => void>();

  const attach = (ed: editor.ICodeEditor) => {
    if (cleanups.has(ed)) return;
    const collection = ed.createDecorationsCollection();
    const apply = () => {
      const model = ed.getModel();
      if (!model) return collection.clear();
      const marks = marksFor(fileCoverage(model.uri.fsPath), model.getLineCount());
      collection.set(
        marks.map((m) => ({
          range: new monaco.Range(m.line, 1, m.line, 1),
          options: {
            isWholeLine: true,
            linesDecorationsClassName: m.kind === "hit" ? HIT_CLASS : MISS_CLASS,
            className: m.kind === "miss" ? MISS_LINE_CLASS : undefined,
          },
        })),
      );
    };
    apply();
    const changeModel = ed.onDidChangeModel(apply);
    const offStore = subscribeCoverage(apply);
    const off = () => {
      changeModel.dispose();
      offStore();
      collection.clear();
    };
    cleanups.set(ed, off);
    ed.onDidDispose(() => {
      off();
      cleanups.delete(ed);
    });
  };

  for (const ed of monaco.editor.getEditors()) attach(ed);
  const created = monaco.editor.onDidCreateEditor(attach);
  return () => {
    created.dispose();
    for (const off of cleanups.values()) off();
    cleanups.clear();
  };
}
