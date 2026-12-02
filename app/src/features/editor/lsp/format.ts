// Formatting: "Format document" (Monaco's own action, backed by a provider), and format on save.
//
// Verible does the work (`indie fmt`, via the `lsp_format` command): the editor's text goes to
// Rust, which formats it as a scratch file and returns the new text. The text is applied to the
// model as one small edit (common prefix and suffix are kept), so the cursor and scroll position
// stay put and Undo reverts the whole format in one step. The file on disk is never touched by
// formatting itself; saving does that.

import type * as MonacoNs from "monaco-editor/editor/editor.api";

import { createStore, safeStorage } from "../../../core/store.ts";
import { lspBridge } from "./bridge.ts";
import { LANGUAGES, pathOfModel } from "./binding.ts";
import { minimalEdit, toMonacoRange } from "./protocol.ts";
import type { TextEdit } from "./protocol.ts";

const STORAGE_KEY = "indie.lsp.formatOnSave";

export interface FormatState {
  /** Format on save (a setting, default off). */
  onSave: boolean;
  /** Why the last format did nothing (syntax error, Verible missing, ...). */
  lastError: string | null;
}

export const formatStore = createStore<FormatState>({ onSave: safeStorage.get(STORAGE_KEY) === "1", lastError: null });

export function setFormatOnSave(on: boolean): void {
  safeStorage.set(STORAGE_KEY, on ? "1" : "0");
  formatStore.set((s) => ({ ...s, onSave: on }));
}

export type FormatResult = "formatted" | "unchanged" | "failed";

type Model = MonacoNs.editor.ITextModel;

/** What formatting `model` would change, or `null` when nothing changes. Throws on failure. */
export async function computeFormatEdit(model: { uri: { path: string }; getValue(eol?: number): string }): Promise<{ edit: TextEdit | null; before: string }> {
  const before = model.getValue(1);
  const outcome = await lspBridge.format(pathOfModel(model), before);
  if (outcome.text === null) {
    const first = outcome.problems[0];
    if (first) {
      const at = first.line ? ` at ${first.line}${first.column ? `:${first.column}` : ""}` : "";
      throw new Error(`Not formatted: ${first.message}${at}`);
    }
    return { edit: null, before };
  }
  return { edit: minimalEdit(before, outcome.text), before };
}

/** Formats the model in place. Never throws: the outcome and the reason land in `formatStore`. */
export async function formatModel(model: Model): Promise<FormatResult> {
  const version = model.getVersionId();
  try {
    const { edit } = await computeFormatEdit(model);
    if (model.getVersionId() !== version) {
      formatStore.set((s) => ({ ...s, lastError: "Not formatted: the file changed while formatting" }));
      return "failed";
    }
    formatStore.set((s) => ({ ...s, lastError: null }));
    if (!edit) return "unchanged";
    model.pushStackElement();
    model.pushEditOperations([], [{ range: toMonacoRange(edit.range), text: edit.newText }], () => null);
    model.pushStackElement();
    return "formatted";
  } catch (e) {
    formatStore.set((s) => ({ ...s, lastError: e instanceof Error ? e.message : String(e) }));
    return "failed";
  }
}

/** The before-save hook: formats Verilog/SystemVerilog models when the setting is on. */
export async function formatBeforeSave(model: Model | null | undefined): Promise<void> {
  if (!model || !formatStore.get().onSave) return;
  if (!(LANGUAGES as readonly string[]).includes(model.getLanguageId())) return;
  await formatModel(model);
}

/** Makes Monaco's "Format Document" (Shift+Alt+F, context menu) work for Verilog files. */
export function registerFormatting(monaco: typeof MonacoNs): MonacoNs.IDisposable {
  const provider: MonacoNs.languages.DocumentFormattingEditProvider = {
    displayName: "Verible",
    async provideDocumentFormattingEdits(model) {
      try {
        const { edit } = await computeFormatEdit(model);
        formatStore.set((s) => ({ ...s, lastError: null }));
        return edit ? [{ range: toMonacoRange(edit.range), text: edit.newText }] : [];
      } catch (e) {
        formatStore.set((s) => ({ ...s, lastError: e instanceof Error ? e.message : String(e) }));
        return [];
      }
    },
  };
  const subs = LANGUAGES.map((l) => monaco.languages.registerDocumentFormattingEditProvider(l, provider));
  return { dispose: () => subs.forEach((s) => s.dispose()) };
}
