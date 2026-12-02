// One Monaco model per open file. Models outlive the editor widget (which is created per
// visible tab), so undo history and unsaved edits survive tab switches.

import { setTabDirty } from "../../../core/tabs.ts";
import { baseName } from "../../../core/paths.ts";
import { onBufferClosed, tabIdFor } from "../api.ts";
import type { FileBuffer } from "../api.ts";
import { languageIdForFileName, monaco } from "./setup.ts";

export interface ModelEntry {
  key: string;
  path: string;
  model: monaco.editor.ITextModel;
  /** Model version that matches what is on disk. */
  savedVersion: number;
  viewState: monaco.editor.ICodeEditorViewState | null;
  subscription: monaco.IDisposable;
}

const models = new Map<string, ModelEntry>();
const changeListeners = new Set<() => void>();

/** Called when a model is created or disposed (markers must be re-applied). */
export function onModelsChanged(cb: () => void): () => void {
  changeListeners.add(cb);
  return () => changeListeners.delete(cb);
}

function notify(): void {
  for (const l of [...changeListeners]) l();
}

export function forEachModel(fn: (entry: ModelEntry) => void): void {
  for (const entry of models.values()) fn(entry);
}

export function ensureModel(buf: FileBuffer): ModelEntry {
  const existing = models.get(buf.key);
  if (existing) return existing;

  const uri = monaco.Uri.file(buf.path);
  const model =
    monaco.editor.getModel(uri) ?? monaco.editor.createModel(buf.savedText, languageIdForFileName(baseName(buf.path)), uri);
  const entry: ModelEntry = {
    key: buf.key,
    path: buf.path,
    model,
    savedVersion: model.getAlternativeVersionId(),
    viewState: null,
    subscription: { dispose() {} },
  };
  const tabId = tabIdFor(buf.key);
  entry.subscription = model.onDidChangeContent(() => {
    setTabDirty(tabId, model.getAlternativeVersionId() !== entry.savedVersion);
  });
  buf.capture = () => {
    const version = model.getAlternativeVersionId();
    return {
      text: model.getValue(),
      commit: () => {
        entry.savedVersion = version;
        setTabDirty(tabId, model.getAlternativeVersionId() !== version);
      },
    };
  };
  models.set(buf.key, entry);
  notify();
  return entry;
}

function disposeModel(key: string): void {
  const entry = models.get(key);
  if (!entry) return;
  entry.subscription.dispose();
  entry.model.dispose();
  models.delete(key);
  notify();
}

onBufferClosed(disposeModel);
