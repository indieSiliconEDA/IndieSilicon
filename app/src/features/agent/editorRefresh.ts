// After an approved edit is written to disk, bring an open editor tab of that file up to date.
// Kept apart from `api.ts` because it touches Monaco.

import * as monaco from "monaco-editor/editor/editor.api";

import { pathKey, resolveAgainst } from "../../core/paths.ts";
import { getBuffer } from "../editor/api.ts";
import { getProjectRoot } from "../project/api.ts";
import { onEditApplied } from "./api.ts";

/**
 * Replaces the text of the open model with `content` as one undoable edit and marks it saved
 * (it is what is on disk now). Files that are not open need nothing: they are read when opened.
 */
export function refreshOpenFile(path: string, content: string): void {
  const root = getProjectRoot();
  if (!root) return;
  const buf = getBuffer(pathKey(resolveAgainst(root, path)));
  if (!buf) return;
  const model = monaco.editor.getModel(monaco.Uri.file(buf.path));
  if (model) {
    model.pushEditOperations([], [{ range: model.getFullModelRange(), text: content }], () => null);
    // Marks exactly this version as the saved one, so the tab does not show a dirty dot.
    buf.capture?.().commit();
  }
  buf.savedText = content;
}

export function installEditorRefresh(): () => void {
  return onEditApplied((applied) => refreshOpenFile(applied.path, applied.new_content));
}
