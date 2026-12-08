// Public API of the editor feature. It deliberately does not import Monaco, so other
// features (and their tests) can call `openFile` without loading the editor.
//
// Text of an open file lives in a Monaco model once its tab has been shown. Until then
// (and for the dirty check) this module keeps a plain `FileBuffer`.

import { baseName, pathKey, resolveAgainst } from "../../core/paths.ts";
import { createStore, useStore } from "../../core/store.ts";
import { isTabOpen, openTab, setTabDirty, tabsStore } from "../../core/tabs.ts";
import { api } from "../../ipc/index.ts";
import { afterSave, getProjectRoot } from "../project/api.ts";

export interface FileBuffer {
  /** `pathKey` of the file; the tab id is `file:<key>`. */
  key: string;
  /** Absolute host path, as sent to Rust. */
  path: string;
  /** Text as last read from or written to disk. */
  savedText: string;
  /**
   * Set by the Monaco model once it exists. `capture` freezes the current text and returns
   * a `commit` that marks exactly that version as saved (edits typed while the write was
   * in flight stay dirty).
   */
  capture?: () => { text: string; commit: () => void };
}

const buffers = new Map<string, FileBuffer>();

export const tabIdFor = (key: string) => `file:${key}`;

export function getBuffer(key: string): FileBuffer | undefined {
  return buffers.get(key);
}

export function allBuffers(): FileBuffer[] {
  return [...buffers.values()];
}

/** A pending "scroll to line:column" for a file, consumed by its editor. */
export interface RevealRequest {
  key: string;
  line: number;
  column: number;
  nonce: number;
}

export const revealStore = createStore<RevealRequest | null>(null);
let revealNonce = 0;

/** The last editor problem (a file that could not be read or saved), shown in the status bar. */
export const editorErrorStore = createStore<string | null>(null);

export function useEditorError(): string | null {
  return useStore(editorErrorStore);
}

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * Opens `path` (absolute, or relative to the project root) in an editor tab and optionally
 * moves the cursor to a 1-based line and column.
 */
export async function openFile(path: string, at?: { line?: number; column?: number }): Promise<void> {
  const abs = resolveAgainst(getProjectRoot() ?? "", path);
  const key = pathKey(abs);
  try {
    if (!buffers.has(key)) {
      const text = await api.readFile(abs);
      // Another call may have opened it while we were reading.
      if (!buffers.has(key)) buffers.set(key, { key, path: abs, savedText: text });
    }
  } catch (e) {
    editorErrorStore.set(`Could not open ${baseName(abs)}: ${message(e)}`);
    return;
  }
  editorErrorStore.set(null);
  openTab({ id: tabIdFor(key), kind: "file", title: baseName(abs), params: { path: abs, key } });
  if (at?.line) revealStore.set({ key, line: at.line, column: at.column ?? 1, nonce: ++revealNonce });
}

type BeforeSaveHook = (key: string) => void | Promise<void>;
const beforeSaveHooks = new Set<BeforeSaveHook>();

/**
 * Runs `fn` just before a file is written, so it can still change the text (format on save,
 * 2E). A hook that throws never blocks the save. Returns an unsubscribe.
 */
export function addBeforeSaveHook(fn: BeforeSaveHook): () => void {
  beforeSaveHooks.add(fn);
  return () => beforeSaveHooks.delete(fn);
}

/** Writes the file to disk. No-op when the file isn't open or isn't dirty. */
export async function saveFile(key: string): Promise<void> {
  const buf = buffers.get(key);
  if (!buf) return;
  for (const hook of [...beforeSaveHooks]) {
    try {
      await hook(key);
    } catch {
      // The hook reports its own problems; saving what the human typed matters more.
    }
  }
  const snap = buf.capture?.();
  const text = snap?.text ?? buf.savedText;
  if (text === buf.savedText && !tabsStore.get().dirty[tabIdFor(key)]) return;
  // Changed on disk since it was opened or saved here (the terminal, another program): writing
  // now would silently undo that change, so the save stops and says so.
  const disk = await api.readFile(buf.path).catch(() => null);
  if (disk !== null && disk !== buf.savedText && disk !== text) {
    const why = `${baseName(buf.path)} was changed outside the editor (for example in the terminal) after you opened it, so it was not saved over that change. Copy your edits, close the tab without saving, open the file again and paste them back.`;
    editorErrorStore.set(why);
    throw new Error(why);
  }
  try {
    await api.writeFile(buf.path, text);
  } catch (e) {
    editorErrorStore.set(`Could not save ${baseName(buf.path)}: ${message(e)}`);
    throw e;
  }
  buf.savedText = text;
  snap?.commit();
  if (!snap) setTabDirty(tabIdFor(key), false);
  editorErrorStore.set(null);
  void afterSave(buf.path);
}

/**
 * Brings open files up to date with the disk (the terminal or another program changed them).
 * A tab without unsaved edits takes the new text; one with unsaved edits is left alone and the
 * editor says so (its save would refuse to overwrite, see `saveFile`). Returns the changed keys.
 */
export async function syncWithDisk(replace: (buf: FileBuffer, text: string) => void): Promise<string[]> {
  const changed: string[] = [];
  for (const buf of allBuffers()) {
    const disk = await api.readFile(buf.path).catch(() => null);
    if (disk === null || disk === buf.savedText || buffers.get(buf.key) !== buf) continue;
    changed.push(buf.key);
    if (tabsStore.get().dirty[tabIdFor(buf.key)]) {
      editorErrorStore.set(`${baseName(buf.path)} was changed outside the editor (for example in the terminal) while you have unsaved edits here.`);
      continue;
    }
    replace(buf, disk);
    buf.savedText = disk;
  }
  return changed;
}

/** Saves every dirty file. Rejects on the first failure. */
export async function saveAll(): Promise<void> {
  const dirty = tabsStore.get().dirty;
  for (const buf of allBuffers()) {
    if (dirty[tabIdFor(buf.key)]) await saveFile(buf.key);
  }
}

/** Saves the file of the active tab, if it is a text file. */
export async function saveActive(): Promise<void> {
  const { activeId, tabs } = tabsStore.get();
  const tab = tabs.find((t) => t.id === activeId);
  if (tab?.kind === "file") await saveFile(String(tab.params?.["key"]));
}

type ClosedListener = (key: string) => void;
const closedListeners = new Set<ClosedListener>();

/** Called when a file's tab is closed and its buffer dropped (the Monaco model uses it). */
export function onBufferClosed(cb: ClosedListener): () => void {
  closedListeners.add(cb);
  return () => closedListeners.delete(cb);
}

export function closeBuffer(key: string): void {
  if (isTabOpen(tabIdFor(key))) return;
  buffers.delete(key);
  for (const l of [...closedListeners]) l(key);
}

/** Test helper. */
export function resetEditorState(): void {
  buffers.clear();
  revealStore.set(null);
  editorErrorStore.set(null);
}
