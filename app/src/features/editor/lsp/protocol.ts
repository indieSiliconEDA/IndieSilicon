// The slice of the Language Server Protocol the editor uses, plus the pure conversions between
// LSP and the editor's own conventions. No Monaco and no React in here, so jsdom can test it.
//
// LSP positions are 0-based line and UTF-16 code unit offset. Monaco's are 1-based line and
// column, and its columns are UTF-16 code units too, so the conversion is "add or subtract 1".

export interface Position {
  line: number;
  character: number;
}

export interface Range {
  start: Position;
  end: Position;
}

export interface Location {
  uri: string;
  range: Range;
}

export interface LocationLink {
  targetUri: string;
  targetRange: Range;
  targetSelectionRange: Range;
}

export interface MarkupContent {
  kind: "plaintext" | "markdown";
  value: string;
}

export type MarkedString = string | { language: string; value: string };

export interface Hover {
  contents: MarkupContent | MarkedString | MarkedString[];
  range?: Range;
}

export interface Diagnostic {
  range: Range;
  /** 1 error, 2 warning, 3 information, 4 hint. Missing means error. */
  severity?: number;
  code?: string | number;
  source?: string;
  message: string;
  tags?: number[];
}

export interface TextEdit {
  range: Range;
  newText: string;
}

export interface CompletionItem {
  label: string | { label: string; detail?: string; description?: string };
  kind?: number;
  detail?: string;
  documentation?: string | MarkupContent;
  sortText?: string;
  filterText?: string;
  insertText?: string;
  /** 1 plain text, 2 snippet. */
  insertTextFormat?: number;
  textEdit?: TextEdit | { newText: string; insert: Range; replace: Range };
  additionalTextEdits?: TextEdit[];
  preselect?: boolean;
  commitCharacters?: string[];
}

export interface CompletionList {
  isIncomplete: boolean;
  items: CompletionItem[];
}

export interface DocumentSymbol {
  name: string;
  detail?: string;
  kind: number;
  range: Range;
  selectionRange: Range;
  children?: DocumentSymbol[];
}

export interface SymbolInformation {
  name: string;
  kind: number;
  location: Location;
  containerName?: string;
}

export interface TextDocumentContentChangeEvent {
  /** Missing means the whole document is replaced by `text`. */
  range?: Range;
  text: string;
}

export interface ServerCapabilities {
  textDocumentSync?: number | { openClose?: boolean; change?: number; save?: boolean | object };
  hoverProvider?: boolean | object;
  definitionProvider?: boolean | object;
  completionProvider?: { triggerCharacters?: string[]; resolveProvider?: boolean };
  documentSymbolProvider?: boolean | object;
  [key: string]: unknown;
}

// ---------- positions and ranges -------------------------------------------------------------

export interface MonacoPos {
  lineNumber: number;
  column: number;
}

export interface MonacoRange {
  startLineNumber: number;
  startColumn: number;
  endLineNumber: number;
  endColumn: number;
}

export const toLspPosition = (p: MonacoPos): Position => ({ line: p.lineNumber - 1, character: p.column - 1 });

export const toLspRange = (r: MonacoRange): Range => ({
  start: { line: r.startLineNumber - 1, character: r.startColumn - 1 },
  end: { line: r.endLineNumber - 1, character: r.endColumn - 1 },
});

export const toMonacoRange = (r: Range): MonacoRange => ({
  startLineNumber: r.start.line + 1,
  startColumn: r.start.character + 1,
  endLineNumber: r.end.line + 1,
  endColumn: r.end.character + 1,
});

// ---------- text synchronisation -------------------------------------------------------------

/** `TextDocumentSyncKind` from the server's capabilities: 0 none, 1 full, 2 incremental. */
export function syncKind(caps: ServerCapabilities | null | undefined): 0 | 1 | 2 {
  const s = caps?.textDocumentSync;
  const kind = typeof s === "number" ? s : s?.change;
  return kind === 1 || kind === 2 ? kind : 0;
}

/** A Monaco content change (what `model.onDidChangeContent` reports). */
export interface MonacoChange {
  range: MonacoRange;
  text: string;
}

/**
 * The LSP change list for one Monaco edit event. Monaco reports the changes of one edit in
 * descending document order, so applying them one after the other is right.
 */
export function toLspChanges(changes: readonly MonacoChange[], isFlush: boolean, fullText: () => string): TextDocumentContentChangeEvent[] {
  if (isFlush) return [{ text: fullText() }];
  return changes.map((c) => ({ range: toLspRange(c.range), text: c.text }));
}

// ---------- files and URIs -------------------------------------------------------------------

/**
 * The URI of an absolute host path, spelled the way VS Code does (lower-case drive letter,
 * encoded colon). The bridge answers in whatever spelling it was sent, and `uriToPath`
 * accepts any spelling.
 */
export function pathToUri(path: string): string {
  let p = path.replace(/\\/g, "/");
  // The verbatim forms canonicalize gives: `\\?\UNC\host\share` is `//host/share`, `\\?\C:\x` is `C:/x`.
  if (p.startsWith("//?/UNC/")) p = `//${p.slice(8)}`;
  else if (p.startsWith("//?/")) p = p.slice(4);
  const drive = /^([A-Za-z]):(\/.*)?$/.exec(p);
  const enc = (s: string) => s.split("/").map(encodeURIComponent).join("/");
  if (drive) return `file:///${drive[1]!.toLowerCase()}%3A${enc(drive[2] ?? "/")}`;
  if (p.startsWith("//")) {
    // UNC: file://server/share/...
    const rest = p.slice(2);
    const slash = rest.indexOf("/");
    return slash < 0 ? `file://${rest}` : `file://${rest.slice(0, slash)}${enc(rest.slice(slash))}`;
  }
  return `file://${enc(p.startsWith("/") ? p : `/${p}`)}`;
}

/** The absolute host path (forward slashes) of a `file:` URI, or `null` for other schemes. */
export function uriToPath(uri: string): string | null {
  if (!/^file:/i.test(uri)) return null;
  let rest = uri.replace(/^file:/i, "");
  let host = "";
  if (rest.startsWith("//")) {
    rest = rest.slice(2);
    const slash = rest.indexOf("/");
    host = slash < 0 ? rest : rest.slice(0, slash);
    rest = slash < 0 ? "/" : rest.slice(slash);
  }
  let path: string;
  try {
    path = decodeURIComponent(rest);
  } catch {
    path = rest;
  }
  if (host && host !== "localhost") return `//${host}${path}`;
  if (/^\/[A-Za-z]:/.test(path)) path = path.slice(1);
  return path;
}

// ---------- diagnostics ----------------------------------------------------------------------

export type Severity = "error" | "warning" | "note";

export function severityOf(d: Diagnostic): Severity {
  switch (d.severity) {
    case 2:
      return "warning";
    case 3:
    case 4:
      return "note";
    default:
      return "error";
  }
}

/** The text shown for a diagnostic code. */
export function codeText(code: Diagnostic["code"]): string | undefined {
  return code === undefined || code === "" ? undefined : String(code);
}

// ---------- hover and documentation ----------------------------------------------------------

export interface Markdown {
  value: string;
}

/** Hover contents as Markdown strings (language-tagged strings become code fences). */
export function hoverMarkdown(contents: Hover["contents"]): Markdown[] {
  const one = (c: MarkedString | MarkupContent): Markdown | null => {
    if (typeof c === "string") return c.trim() ? { value: c } : null;
    if ("kind" in c) {
      const text = c.value;
      if (!text.trim()) return null;
      return { value: c.kind === "plaintext" ? escapeMarkdown(text) : text };
    }
    return c.value.trim() ? { value: "```" + c.language + "\n" + c.value + "\n```" } : null;
  };
  const list = Array.isArray(contents) ? contents : [contents];
  return list.map(one).filter((m): m is Markdown => m !== null);
}

export function escapeMarkdown(text: string): string {
  return text.replace(/[\\`*_{}[\]()#+\-.!<>|]/g, "\\$&");
}

// ---------- locations ------------------------------------------------------------------------

export interface FlatLocation {
  uri: string;
  range: Range;
}

/** Normalises the three shapes of a definition answer to a list of locations. */
export function flattenLocations(result: Location | Location[] | LocationLink[] | null | undefined): FlatLocation[] {
  if (!result) return [];
  const list = Array.isArray(result) ? result : [result];
  const out: FlatLocation[] = [];
  for (const item of list as Array<Location | LocationLink>) {
    if ("targetUri" in item) out.push({ uri: item.targetUri, range: item.targetSelectionRange ?? item.targetRange });
    else if ("uri" in item) out.push({ uri: item.uri, range: item.range });
  }
  return out;
}

// ---------- document symbols -----------------------------------------------------------------

export interface OutlineItem {
  name: string;
  detail: string;
  kind: number;
  /** 1-based, ready for `openFile`. */
  line: number;
  column: number;
  children: OutlineItem[];
}

function isDocumentSymbol(s: DocumentSymbol | SymbolInformation): s is DocumentSymbol {
  return "selectionRange" in s;
}

/** A tree for the outline view from either answer shape (nested, or flat with containers). */
export function toOutline(symbols: Array<DocumentSymbol | SymbolInformation> | null | undefined): OutlineItem[] {
  if (!symbols) return [];
  const fromNested = (s: DocumentSymbol): OutlineItem => ({
    name: s.name,
    detail: s.detail ?? "",
    kind: s.kind,
    line: s.selectionRange.start.line + 1,
    column: s.selectionRange.start.character + 1,
    children: (s.children ?? []).map(fromNested),
  });
  const roots: OutlineItem[] = [];
  const byName = new Map<string, OutlineItem>();
  for (const s of symbols) {
    if (isDocumentSymbol(s)) {
      roots.push(fromNested(s));
      continue;
    }
    const item: OutlineItem = {
      name: s.name,
      detail: "",
      kind: s.kind,
      line: s.location.range.start.line + 1,
      column: s.location.range.start.character + 1,
      children: [],
    };
    const parent = s.containerName ? byName.get(s.containerName) : undefined;
    (parent ? parent.children : roots).push(item);
    byName.set(s.name, item);
  }
  return roots;
}

/** Human names of LSP `SymbolKind` values, for the outline's labels. */
export const SYMBOL_KIND_NAMES: Record<number, string> = {
  1: "file",
  2: "module",
  3: "namespace",
  4: "package",
  5: "class",
  6: "method",
  7: "property",
  8: "field",
  9: "constructor",
  10: "enum",
  11: "interface",
  12: "function",
  13: "variable",
  14: "constant",
  15: "string",
  16: "number",
  17: "boolean",
  18: "array",
  19: "object",
  20: "key",
  21: "null",
  22: "enum member",
  23: "struct",
  24: "event",
  25: "operator",
  26: "type parameter",
};

// ---------- text diffs -----------------------------------------------------------------------

/**
 * The smallest single edit that turns `oldText` into `newText` (common prefix and suffix are
 * kept), as an LSP-style range over `oldText`. `null` when they are equal. Replacing the whole
 * document would move the cursor and scroll position; this keeps them where they were.
 */
export function minimalEdit(oldText: string, newText: string): TextEdit | null {
  if (oldText === newText) return null;
  const max = Math.min(oldText.length, newText.length);
  let start = 0;
  while (start < max && oldText.charCodeAt(start) === newText.charCodeAt(start)) start++;
  let endOld = oldText.length;
  let endNew = newText.length;
  while (endOld > start && endNew > start && oldText.charCodeAt(endOld - 1) === newText.charCodeAt(endNew - 1)) {
    endOld--;
    endNew--;
  }
  // Do not split a surrogate pair.
  const isHigh = (c: number) => c >= 0xd800 && c <= 0xdbff;
  if (start > 0 && isHigh(oldText.charCodeAt(start - 1))) start--;
  const positionAt = (text: string, offset: number): Position => {
    let line = 0;
    let lineStart = 0;
    for (let i = 0; i < offset; i++) {
      if (text.charCodeAt(i) === 10) {
        line++;
        lineStart = i + 1;
      }
    }
    return { line, character: offset - lineStart };
  };
  return {
    range: { start: positionAt(oldText, start), end: positionAt(oldText, endOld) },
    newText: newText.slice(start, endNew),
  };
}
