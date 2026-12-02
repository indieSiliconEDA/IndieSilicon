// "Show drivers" and "Show loads" in the editor's context menu, and as commands. Same approach as 3D's
// "Add to waveform" and 5C's "Show in schematic": Monaco's global `onDidCreateEditor` attaches to every
// editor, so the editor feature is not edited. Monaco is imported lazily so tests never load it.

import type { editor } from "monaco-editor/editor/editor.api";

import { currentEditor, identifierInEditor } from "../waveform/editorAction.ts";
import { traceIdentifier } from "./trace.ts";
import type { Focus } from "./trace.ts";

export const DRIVERS_ACTION_ID = "indie.showDrivers";
export const LOADS_ACTION_ID = "indie.showLoads";

/** Traces the identifier under the cursor (or the selection). Returns false when there is none. */
export async function traceFromEditor(ed: editor.ICodeEditor, focus: Focus): Promise<boolean> {
  const name = identifierInEditor(ed);
  const model = ed.getModel();
  const pos = ed.getPosition();
  if (!name || !model || !pos) return false;
  const file = model.uri.scheme === "file" ? model.uri.fsPath : undefined;
  await traceIdentifier({ name, ...(file ? { file } : {}), line: pos.lineNumber }, focus);
  return true;
}

/** The command's body: the focused editor, if any. */
export async function traceFromCurrentEditor(focus: Focus): Promise<void> {
  const ed = await currentEditor();
  if (ed) await traceFromEditor(ed, focus);
}

/** Adds the actions to existing and future editors. Returns a cleanup. */
export async function installEditorActions(): Promise<() => void> {
  const monaco = await import("monaco-editor/editor/editor.api");
  const attach = (ed: editor.ICodeEditor) => {
    const standalone = ed as editor.IStandaloneCodeEditor;
    const drivers = standalone.addAction({
      id: DRIVERS_ACTION_ID,
      label: "Show drivers",
      contextMenuGroupId: "navigation",
      contextMenuOrder: 1.61,
      run: (target: editor.ICodeEditor) => void traceFromEditor(target, "drivers"),
    });
    const loads = standalone.addAction({
      id: LOADS_ACTION_ID,
      label: "Show loads",
      contextMenuGroupId: "navigation",
      contextMenuOrder: 1.62,
      run: (target: editor.ICodeEditor) => void traceFromEditor(target, "loads"),
    });
    return () => {
      drivers.dispose();
      loads.dispose();
    };
  };
  const cleanups = monaco.editor.getEditors().map(attach);
  const sub = monaco.editor.onDidCreateEditor((ed) => {
    cleanups.push(attach(ed));
  });
  return () => {
    sub.dispose();
    for (const c of cleanups) c();
  };
}
