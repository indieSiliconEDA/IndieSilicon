// Editor side of cross-probing: the cursor's line lights up the cells it created, and the
// context-menu action "Show in schematic" opens the viewer on them. Same approach as 3D's
// "Add to waveform" and 3E's coverage gutter: Monaco's global `onDidCreateEditor` attaches to
// every editor, so the editor feature (2A's) is not edited. Monaco is imported lazily so that
// tests and the non-editor parts never load it.

import type { editor } from "monaco-editor/editor/editor.api";

import { highlightEditorLine, showInSchematic } from "./api.ts";

export const ACTION_ID = "indie.showInSchematic";

/** How long the cursor must rest before the schematic is updated (arrow-key repeat is fast). */
const DEBOUNCE_MS = 120;

function filePathOf(ed: editor.ICodeEditor): string | null {
  const model = ed.getModel();
  // Files of the project are `file:` models; the diff and settings editors are not.
  return model && model.uri.scheme === "file" ? model.uri.fsPath : null;
}

/** "Show in schematic" for the line of the cursor. Returns how many cells it found. */
export async function showCursorLine(ed: editor.ICodeEditor): Promise<number> {
  const path = filePathOf(ed);
  const pos = ed.getPosition();
  if (!path || !pos) return 0;
  return showInSchematic(path, pos.lineNumber);
}

/** The editor to act on: the one with focus, else the first with a model. */
export async function currentEditor(): Promise<editor.ICodeEditor | null> {
  const monaco = await import("monaco-editor/editor/editor.api");
  const editors = monaco.editor.getEditors();
  return editors.find((e) => e.hasTextFocus()) ?? editors.find((e) => e.getModel() !== null) ?? null;
}

/** Adds the action and the cursor listener to existing and future editors. Returns a cleanup. */
export async function installEditorSync(): Promise<() => void> {
  const monaco = await import("monaco-editor/editor/editor.api");
  const cleanups: Array<() => void> = [];
  const attach = (ed: editor.ICodeEditor) => {
    const standalone = ed as editor.IStandaloneCodeEditor;
    const action = standalone.addAction({
      id: ACTION_ID,
      label: "Show in schematic",
      contextMenuGroupId: "navigation",
      contextMenuOrder: 1.7,
      run: (target: editor.ICodeEditor) => void showCursorLine(target),
    });
    let timer: ReturnType<typeof setTimeout> | undefined;
    const cursor = ed.onDidChangeCursorPosition((e) => {
      clearTimeout(timer);
      timer = setTimeout(() => {
        const path = filePathOf(ed);
        if (path) highlightEditorLine(path, e.position.lineNumber);
      }, DEBOUNCE_MS);
    });
    cleanups.push(() => {
      clearTimeout(timer);
      cursor.dispose();
      action.dispose();
    });
  };
  for (const ed of monaco.editor.getEditors()) attach(ed);
  const created = monaco.editor.onDidCreateEditor(attach);
  return () => {
    created.dispose();
    for (const c of cleanups) c();
  };
}
