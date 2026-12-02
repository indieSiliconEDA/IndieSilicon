// Connects the LSP client to Monaco: keeps the server's copy of every Verilog/SystemVerilog
// model up to date, turns published diagnostics into markers (owner "slang") and Problems
// entries, and provides hover, definition, completion and document symbols.
//
// Monaco is passed in (`deps.monaco`) instead of imported, so the whole binding runs in jsdom
// tests against a small fake. The real module is `editor/monaco/setup.ts`.

import type * as MonacoNs from "monaco-editor/editor/editor.api";

import { pathKey } from "../../../core/paths.ts";
import type { LspClient } from "./client.ts";
import { onClient } from "./session.ts";
import {
  codeText,
  flattenLocations,
  hoverMarkdown,
  pathToUri,
  severityOf,
  toLspChanges,
  toLspPosition,
  toMonacoRange,
  uriToPath,
} from "./protocol.ts";
import type { CompletionItem, Diagnostic, DocumentSymbol, Range, Severity, SymbolInformation } from "./protocol.ts";
import { ERR, RpcError } from "./rpc.ts";

type Monaco = typeof MonacoNs;

export const MARKER_OWNER = "slang";
export const LANGUAGES = ["verilog", "systemverilog"] as const;

/** A diagnostic as the Problems panel wants it. */
export interface SlangProblem {
  severity: Severity;
  file: string;
  line: number;
  column: number;
  code?: string;
  message: string;
}

export interface BindingDeps {
  monaco: Monaco;
  /** Reads a project file's text (for peeking at definitions in files that are not open). */
  readFile(path: string): Promise<string>;
  /** Opens a file in an editor tab at a 1-based position. */
  openFile(path: string, at: { line: number; column: number }): void | Promise<void>;
  /** Replaces the Problems entries that come from the language server. */
  setProblems(problems: SlangProblem[]): void;
  /** Tells the outline a document changed. */
  documentChanged?(key: string): void;
}

/** The absolute host path of a model: the editor builds model URIs with `Uri.file(path)`. */
export function pathOfUri(uri: { path: string }): string {
  return /^\/[A-Za-z]:/.test(uri.path) ? uri.path.slice(1) : uri.path;
}

export const pathOfModel = (model: { uri: { path: string } }): string => pathOfUri(model.uri);

export const uriOfModel = (model: { uri: { path: string } }): string => pathToUri(pathOfModel(model));

/** Monaco's `SymbolKind` is LSP's minus one. */
export const toMonacoSymbolKind = (kind: number): number => Math.max(0, kind - 1);

/** LSP `CompletionItemKind` to the name of Monaco's enum member. */
const COMPLETION_KIND: Record<number, keyof typeof MonacoNs.languages.CompletionItemKind> = {
  1: "Text",
  2: "Method",
  3: "Function",
  4: "Constructor",
  5: "Field",
  6: "Variable",
  7: "Class",
  8: "Interface",
  9: "Module",
  10: "Property",
  11: "Unit",
  12: "Value",
  13: "Enum",
  14: "Keyword",
  15: "Snippet",
  16: "Color",
  17: "File",
  18: "Reference",
  19: "Folder",
  20: "EnumMember",
  21: "Constant",
  22: "Struct",
  23: "Event",
  24: "Operator",
  25: "TypeParameter",
};

const TRIGGER_CHARACTERS = [".", "$", "`"];

export interface Binding {
  dispose(): void;
  /** For tests and the outline: the diagnostics last published for a file key. */
  diagnosticsFor(key: string): Diagnostic[];
}

export function bindMonaco(deps: BindingDeps): Binding {
  const { monaco } = deps;
  let client: LspClient | null = null;
  /** Models the server should know about, by `pathKey`. */
  const tracked = new Map<string, { model: MonacoNs.editor.ITextModel; subs: MonacoNs.IDisposable[] }>();
  const diagnostics = new Map<string, Diagnostic[]>();
  /** Models this binding created only to show a definition's target. */
  const peeked = new Set<string>();
  const disposables: MonacoNs.IDisposable[] = [];
  let disposed = false;

  const isHdl = (m: MonacoNs.editor.ITextModel) => (LANGUAGES as readonly string[]).includes(m.getLanguageId());
  const keyOf = (m: MonacoNs.editor.ITextModel) => pathKey(pathOfModel(m));

  // ---- document synchronisation ----------------------------------------------------------

  function open(model: MonacoNs.editor.ITextModel): void {
    client?.didOpen(uriOfModel(model), model.getLanguageId(), model.getVersionId(), model.getValue());
  }

  function track(model: MonacoNs.editor.ITextModel): void {
    if (disposed || !isHdl(model)) return;
    const key = keyOf(model);
    if (tracked.has(key)) return;
    const subs: MonacoNs.IDisposable[] = [];
    subs.push(
      model.onDidChangeContent((e) => {
        if (!client) return;
        const uri = uriOfModel(model);
        const changes = toLspChanges(e.changes, e.isFlush, () => model.getValue());
        client.didChange(uri, model.getVersionId(), changes, () => model.getValue());
        deps.documentChanged?.(key);
      }),
      model.onWillDispose(() => untrack(model)),
    );
    tracked.set(key, { model, subs });
    open(model);
    applyMarkers(key);
  }

  function untrack(model: MonacoNs.editor.ITextModel): void {
    const key = keyOf(model);
    const entry = tracked.get(key);
    if (!entry || entry.model !== model) return;
    entry.subs.forEach((s) => s.dispose());
    tracked.delete(key);
    peeked.delete(key);
    client?.didClose(uriOfModel(model));
  }

  // ---- diagnostics -------------------------------------------------------------------------

  const MARKER_SEVERITY: Record<Severity, number> = {
    error: monaco.MarkerSeverity.Error,
    warning: monaco.MarkerSeverity.Warning,
    note: monaco.MarkerSeverity.Info,
  };

  function toMarker(model: MonacoNs.editor.ITextModel, d: Diagnostic): MonacoNs.editor.IMarkerData {
    const r = model.validateRange(toMonacoRange(d.range));
    const code = codeText(d.code);
    return {
      severity: MARKER_SEVERITY[severityOf(d)],
      message: d.message,
      source: d.source ?? "slang",
      ...(code ? { code } : {}),
      startLineNumber: r.startLineNumber,
      startColumn: r.startColumn,
      endLineNumber: r.endLineNumber,
      // An empty range is invisible; widen it to the next character.
      endColumn: r.endLineNumber === r.startLineNumber && r.endColumn === r.startColumn ? r.endColumn + 1 : r.endColumn,
    };
  }

  function applyMarkers(key: string): void {
    const entry = tracked.get(key);
    if (!entry) return;
    monaco.editor.setModelMarkers(entry.model, MARKER_OWNER, (diagnostics.get(key) ?? []).map((d) => toMarker(entry.model, d)));
  }

  function publishProblems(): void {
    const problems: SlangProblem[] = [];
    for (const [key, list] of diagnostics) {
      const file = filePaths.get(key) ?? key;
      for (const d of list) {
        const code = codeText(d.code);
        problems.push({
          severity: severityOf(d),
          file,
          line: d.range.start.line + 1,
          column: d.range.start.character + 1,
          ...(code ? { code } : {}),
          message: d.message,
        });
      }
    }
    deps.setProblems(problems);
  }

  /** The path as the server spelled it, for display. */
  const filePaths = new Map<string, string>();

  function onDiagnostics(uri: string, list: Diagnostic[]): void {
    const path = uriToPath(uri);
    if (!path) return;
    const key = pathKey(path);
    filePaths.set(key, path);
    if (list.length === 0) {
      diagnostics.delete(key);
      filePaths.delete(key);
    } else {
      diagnostics.set(key, list);
    }
    applyMarkers(key);
    publishProblems();
  }

  function clearDiagnostics(): void {
    const keys = [...diagnostics.keys()];
    diagnostics.clear();
    filePaths.clear();
    for (const k of keys) applyMarkers(k);
    deps.setProblems([]);
  }

  // ---- the client comes and goes -----------------------------------------------------------

  let offDiagnostics: (() => void) | null = null;

  function attach(next: LspClient | null): void {
    offDiagnostics?.();
    offDiagnostics = null;
    if (client && !next) clearDiagnostics();
    client = next;
    if (!next) return;
    offDiagnostics = next.onDiagnostics(onDiagnostics);
    for (const { model } of tracked.values()) open(model);
  }

  const offClient = onClient(attach);

  for (const m of monaco.editor.getModels()) track(m);
  disposables.push(monaco.editor.onDidCreateModel(track));

  // ---- providers ---------------------------------------------------------------------------

  /** Aborts a request when Monaco cancels the provider call. */
  function abortOn(token: MonacoNs.CancellationToken): AbortController {
    const ac = new AbortController();
    if (token.isCancellationRequested) ac.abort();
    else token.onCancellationRequested(() => ac.abort());
    return ac;
  }

  /** Providers swallow "server not ready" and cancellation, and surface nothing else loudly. */
  async function guarded<T>(fallback: T, work: () => Promise<T>): Promise<T> {
    try {
      return await work();
    } catch (e) {
      if (e instanceof RpcError && (e.code === ERR.timeout || e.code === ERR.serverNotReady || e.code === ERR.requestCancelled || e.code === ERR.closed)) return fallback;
      console.warn("language server request failed:", e);
      return fallback;
    }
  }

  const hover: MonacoNs.languages.HoverProvider = {
    provideHover: (model, position, token) =>
      guarded(null, async () => {
        const c = client;
        if (!c || !tracked.has(keyOf(model))) return null;
        const h = await c.hover(uriOfModel(model), toLspPosition(position), { signal: abortOn(token).signal });
        if (!h) return null;
        const contents = hoverMarkdown(h.contents);
        if (contents.length === 0) return null;
        return { contents, ...(h.range ? { range: toMonacoRange(h.range) } : {}) };
      }),
  };

  /** Makes a model for a file that is not open, so Monaco can show it in a peek. */
  async function ensurePeekModel(path: string): Promise<void> {
    const uri = monaco.Uri.file(path);
    if (monaco.editor.getModel(uri)) return;
    try {
      const text = await deps.readFile(path);
      if (monaco.editor.getModel(uri)) return;
      const lang = /\.(sv|svh)$/i.test(path) ? "systemverilog" : "verilog";
      const model = monaco.editor.createModel(text, lang, uri);
      peeked.add(pathKey(path));
      void model;
    } catch {
      // Outside the project or unreadable: leave the target out of the peek.
    }
  }

  const definition: MonacoNs.languages.DefinitionProvider = {
    provideDefinition: (model, position, token) =>
      guarded<MonacoNs.languages.Location[] | null>(null, async () => {
        const c = client;
        if (!c || !tracked.has(keyOf(model))) return null;
        const result = await c.definition(uriOfModel(model), toLspPosition(position), { signal: abortOn(token).signal });
        const locations = flattenLocations(result);
        const out: MonacoNs.languages.Location[] = [];
        for (const loc of locations) {
          const path = uriToPath(loc.uri);
          if (!path) continue;
          if (!tracked.has(pathKey(path))) await ensurePeekModel(path);
          out.push({ uri: monaco.Uri.file(path), range: toMonacoRange(loc.range) });
        }
        return out;
      }),
  };

  function completionRange(model: MonacoNs.editor.ITextModel, position: MonacoNs.Position): MonacoNs.IRange {
    const w = model.getWordUntilPosition(position);
    return { startLineNumber: position.lineNumber, endLineNumber: position.lineNumber, startColumn: w.startColumn, endColumn: position.column };
  }

  function toSuggestion(item: CompletionItem, model: MonacoNs.editor.ITextModel, position: MonacoNs.Position): MonacoNs.languages.CompletionItem {
    const label = typeof item.label === "string" ? item.label : item.label.label;
    const labelDetail = typeof item.label === "string" ? undefined : item.label;
    const te = item.textEdit;
    let range: MonacoNs.IRange | { insert: MonacoNs.IRange; replace: MonacoNs.IRange };
    let insertText = item.insertText ?? label;
    if (te && "range" in te) {
      range = toMonacoRange(te.range);
      insertText = te.newText;
    } else if (te) {
      range = { insert: toMonacoRange(te.insert), replace: toMonacoRange(te.replace) };
      insertText = te.newText;
    } else {
      range = completionRange(model, position);
    }
    const kindName = COMPLETION_KIND[item.kind ?? 1] ?? "Text";
    const doc = item.documentation;
    const documentation = typeof doc === "string" ? doc : doc ? (doc.kind === "markdown" ? { value: doc.value } : doc.value) : undefined;
    return {
      label: labelDetail ? { label, ...(labelDetail.detail ? { detail: labelDetail.detail } : {}), ...(labelDetail.description ? { description: labelDetail.description } : {}) } : label,
      kind: monaco.languages.CompletionItemKind[kindName],
      insertText,
      range,
      ...(item.insertTextFormat === 2 ? { insertTextRules: monaco.languages.CompletionItemInsertTextRule.InsertAsSnippet } : {}),
      ...(item.detail ? { detail: item.detail } : {}),
      ...(documentation ? { documentation } : {}),
      ...(item.sortText ? { sortText: item.sortText } : {}),
      ...(item.filterText ? { filterText: item.filterText } : {}),
      ...(item.preselect ? { preselect: true } : {}),
      ...(item.commitCharacters ? { commitCharacters: item.commitCharacters } : {}),
      ...(item.additionalTextEdits ? { additionalTextEdits: item.additionalTextEdits.map((e) => ({ range: toMonacoRange(e.range), text: e.newText })) } : {}),
    };
  }

  const completion: MonacoNs.languages.CompletionItemProvider = {
    triggerCharacters: TRIGGER_CHARACTERS,
    provideCompletionItems: (model, position, context, token) =>
      guarded<MonacoNs.languages.CompletionList>({ suggestions: [] }, async () => {
        const c = client;
        if (!c || !tracked.has(keyOf(model))) return { suggestions: [] };
        const trigger = context.triggerKind === monaco.languages.CompletionTriggerKind.TriggerCharacter ? context.triggerCharacter : undefined;
        const items = await c.completion(uriOfModel(model), toLspPosition(position), trigger, { signal: abortOn(token).signal });
        return { suggestions: items.map((i) => toSuggestion(i, model, position)), incomplete: items.incomplete === true };
      }),
  };

  function toMonacoSymbols(list: Array<DocumentSymbol | SymbolInformation>): MonacoNs.languages.DocumentSymbol[] {
    const conv = (s: DocumentSymbol): MonacoNs.languages.DocumentSymbol => ({
      name: s.name,
      detail: s.detail ?? "",
      kind: toMonacoSymbolKind(s.kind),
      tags: [],
      range: toMonacoRange(s.range),
      selectionRange: toMonacoRange(s.selectionRange),
      ...(s.children ? { children: s.children.map(conv) } : {}),
    });
    return list.map((s) => {
      if ("selectionRange" in s) return conv(s);
      const r: Range = s.location.range;
      return {
        name: s.name,
        detail: s.containerName ?? "",
        kind: toMonacoSymbolKind(s.kind),
        tags: [],
        range: toMonacoRange(r),
        selectionRange: toMonacoRange(r),
      };
    });
  }

  const symbols: MonacoNs.languages.DocumentSymbolProvider = {
    displayName: "slang",
    provideDocumentSymbols: (model, token) =>
      guarded<MonacoNs.languages.DocumentSymbol[]>([], async () => {
        const c = client;
        if (!c || !tracked.has(keyOf(model))) return [];
        return toMonacoSymbols(await c.documentSymbols(uriOfModel(model), { signal: abortOn(token).signal }));
      }),
  };

  for (const lang of LANGUAGES) {
    disposables.push(
      monaco.languages.registerHoverProvider(lang, hover),
      monaco.languages.registerDefinitionProvider(lang, definition),
      monaco.languages.registerCompletionItemProvider(lang, completion),
      monaco.languages.registerDocumentSymbolProvider(lang, symbols),
    );
  }

  // Go to definition into another file: open it in a tab, as every other jump in the app does.
  disposables.push(
    monaco.editor.registerEditorOpener({
      openCodeEditor(source, resource, selectionOrPosition) {
        const here = source.getModel();
        if (!here || resource.toString() === here.uri.toString()) return false; // same file: Monaco moves the cursor
        const sel = selectionOrPosition as Partial<MonacoNs.IRange & MonacoNs.IPosition> | undefined;
        const line = sel?.startLineNumber ?? sel?.lineNumber ?? 1;
        const column = sel?.startColumn ?? sel?.column ?? 1;
        const path = pathOfUri(resource);
        void Promise.resolve(deps.openFile(path, { line, column })).catch(() => undefined);
        return true;
      },
    }),
  );

  return {
    diagnosticsFor: (key) => diagnostics.get(key) ?? [],
    dispose() {
      disposed = true;
      offClient();
      offDiagnostics?.();
      for (const d of disposables) d.dispose();
      for (const { model, subs } of tracked.values()) {
        subs.forEach((s) => s.dispose());
        monaco.editor.setModelMarkers(model, MARKER_OWNER, []);
      }
      tracked.clear();
      for (const key of peeked) {
        const m = [...monaco.editor.getModels()].find((x) => pathKey(pathOfModel(x)) === key);
        m?.dispose();
      }
      peeked.clear();
      deps.setProblems([]);
    },
  };
}
