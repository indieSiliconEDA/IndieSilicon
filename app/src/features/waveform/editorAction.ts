// "Add to waveform" for the text editor: a context-menu action on every Monaco editor, and a
// command that works on the focused one. The editor feature is not edited; Monaco's global
// `onDidCreateEditor` lets us attach to editors it creates. Monaco is imported lazily so that
// tests and the non-editor parts never load it.

import type { editor } from "monaco-editor/editor/editor.api";

import { addIdentifierToWaveform, identifierAt } from "./api.ts";
import type { AddResult } from "./api.ts";

export const ACTION_ID = "indie.addToWaveform";

/** The identifier to add: the selection when it is one, else the word under the cursor. */
export function identifierInEditor(ed: editor.ICodeEditor): string | null {
  const model = ed.getModel();
  const pos = ed.getPosition();
  if (!model || !pos) return null;
  const sel = ed.getSelection();
  if (sel && !sel.isEmpty() && sel.startLineNumber === sel.endLineNumber) {
    const text = model.getValueInRange(sel).trim();
    if (/^[A-Za-z_][A-Za-z0-9_$]*$/.test(text)) return text;
  }
  return identifierAt(model.getLineContent(pos.lineNumber), pos.column);
}

export async function addFromEditor(ed: editor.ICodeEditor): Promise<AddResult> {
  const name = identifierInEditor(ed);
  if (!name) return { ok: false, message: "Put the cursor on a signal name first.", added: [] };
  const model = ed.getModel();
  const pos = ed.getPosition();
  // Where the cursor is lets the elaboration index (3F) pick the right module and instance.
  const file = model && model.uri.scheme === "file" ? model.uri.fsPath : undefined;
  return addIdentifierToWaveform(name, { ...(file ? { file } : {}), ...(pos ? { line: pos.lineNumber } : {}) });
}

/** The editor to act on: the one with focus, else the first with a model. */
export async function currentEditor(): Promise<editor.ICodeEditor | null> {
  const monaco = await import("monaco-editor/editor/editor.api");
  const editors = monaco.editor.getEditors();
  return editors.find((e) => e.hasTextFocus()) ?? editors.find((e) => e.getModel() !== null) ?? null;
}

/** Adds the action to existing and future editors. Returns a cleanup. */
export async function installEditorAction(): Promise<() => void> {
  const monaco = await import("monaco-editor/editor/editor.api");
  const attach = (ed: editor.ICodeEditor) => {
    // Editors made by `monaco.editor.create` are standalone ones, which can take actions.
    const standalone = ed as editor.IStandaloneCodeEditor;
    return standalone.addAction({
      id: ACTION_ID,
      label: "Add to waveform",
      contextMenuGroupId: "navigation",
      contextMenuOrder: 1.6,
      run: (target: editor.ICodeEditor) => void addFromEditor(target),
    });
  };
  const disposables = monaco.editor.getEditors().map(attach);
  const sub = monaco.editor.onDidCreateEditor((ed) => {
    disposables.push(attach(ed));
  });
  return () => {
    sub.dispose();
    for (const d of disposables) d.dispose();
  };
}
