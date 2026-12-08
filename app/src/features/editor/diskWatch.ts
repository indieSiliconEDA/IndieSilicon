// Open files follow the disk: `indie fmt`, `indie pdk use` or a script in the terminal (or another
// program) may change a file that is open here. A short poll keeps clean tabs current; see
// `syncWithDisk` for tabs with unsaved edits.

import * as monaco from "monaco-editor/editor/editor.api";

import { syncWithDisk } from "./api.ts";
import type { FileBuffer } from "./api.ts";

/** Replaces the model's text as one undoable edit and marks it saved (it is what is on disk). */
function replaceText(buf: FileBuffer, text: string): void {
  const model = monaco.editor.getModel(monaco.Uri.file(buf.path));
  if (!model || model.getValue() === text) return;
  model.pushEditOperations([], [{ range: model.getFullModelRange(), text }], () => null);
  buf.capture?.().commit();
}

/** Starts the poll; returns the stop function. Skipped while the window is hidden. */
export function startDiskWatch(everyMs = 2000): () => void {
  let busy = false;
  const timer = setInterval(() => {
    if (busy || document.hidden) return;
    busy = true;
    void syncWithDisk(replaceText).finally(() => (busy = false));
  }, everyMs);
  return () => clearInterval(timer);
}
