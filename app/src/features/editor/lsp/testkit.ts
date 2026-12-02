// Test doubles for the language-server feature: a fake Tauri bridge that plays the server's
// part, and a very small fake of the Monaco namespace. Used by the tests only.

import type * as MonacoNs from "monaco-editor/editor/editor.api";

import type { FormatOutcome, LspBridge, LspMessageEvent, LspStatusEvent, ServerState, StartInfo } from "./bridge.ts";
import type { RpcMessage } from "./rpc.ts";

type Handler = (params: unknown, message: RpcMessage) => unknown | Promise<unknown>;

/** Stands in for the Rust host: records what the client sends and answers like a server. */
export class FakeHost implements LspBridge {
  sessions = 0;
  startError: string | null = null;
  startedRoots: string[] = [];
  stops = 0;
  sent: RpcMessage[] = [];
  capabilities: Record<string, unknown> = {
    textDocumentSync: 2,
    hoverProvider: true,
    definitionProvider: true,
    completionProvider: { triggerCharacters: ["."] },
    documentSymbolProvider: true,
  };
  /** Answers by method. A handler that throws `{code, message}` sends an error response. */
  handlers = new Map<string, Handler>();
  /** Holds back the answer of `start` until released. */
  gate: Promise<void> | null = null;
  formatCalls: Array<{ path: string; text: string }> = [];
  formatResult: FormatOutcome | Error = { text: null, problems: [] };
  private msgCbs = new Set<(e: LspMessageEvent) => void>();
  private statusCbs = new Set<(e: LspStatusEvent) => void>();

  async start(root: string): Promise<StartInfo> {
    this.startedRoots.push(root);
    if (this.gate) await this.gate;
    if (this.startError) throw new Error(this.startError);
    this.sessions++;
    return { session: this.sessions, backend: "native" };
  }

  async send(_session: number, message: RpcMessage): Promise<void> {
    this.sent.push(message);
    if (message.id === undefined || typeof message.method !== "string") return;
    const id = message.id;
    const method = message.method;
    queueMicrotask(() => {
      void (async () => {
        try {
          if (method === "initialize") {
            this.push({ jsonrpc: "2.0", id, result: { capabilities: this.capabilities } });
            return;
          }
          const h = this.handlers.get(method);
          if (!h) {
            this.push({ jsonrpc: "2.0", id, error: { code: -32601, message: `no handler for ${method}` } });
            return;
          }
          this.push({ jsonrpc: "2.0", id, result: await h(message.params, message) });
        } catch (e) {
          const err = e as { code?: number; message?: string };
          this.push({ jsonrpc: "2.0", id, error: { code: err.code ?? -32603, message: err.message ?? String(e) } });
        }
      })();
    });
  }

  async stop(): Promise<void> {
    this.stops++;
  }

  async format(path: string, text: string): Promise<FormatOutcome> {
    this.formatCalls.push({ path, text });
    if (this.formatResult instanceof Error) throw this.formatResult;
    return this.formatResult;
  }

  async onMessage(cb: (e: LspMessageEvent) => void): Promise<() => void> {
    this.msgCbs.add(cb);
    return () => this.msgCbs.delete(cb);
  }

  async onStatus(cb: (e: LspStatusEvent) => void): Promise<() => void> {
    this.statusCbs.add(cb);
    return () => this.statusCbs.delete(cb);
  }

  /** The server speaks (a response, a notification or a request). */
  push(message: RpcMessage, session = this.sessions): void {
    for (const cb of [...this.msgCbs]) cb({ session, message });
  }

  status(state: ServerState, extra: Partial<LspStatusEvent> = {}, session = this.sessions): void {
    for (const cb of [...this.statusCbs]) cb({ session, state, restarts: 0, log: [], ...extra });
  }

  /** Messages the client sent, by method. */
  sentMethods(method: string): RpcMessage[] {
    return this.sent.filter((m) => m.method === method);
  }
}

export const flush = async (n = 8): Promise<void> => {
  for (let i = 0; i < n; i++) await Promise.resolve();
};

// ---------- a fake Monaco -------------------------------------------------------------------

type Listener<T> = (e: T) => void;

class Emitter<T> {
  private ls = new Set<Listener<T>>();
  event = (cb: Listener<T>): MonacoNs.IDisposable => {
    this.ls.add(cb);
    return { dispose: () => this.ls.delete(cb) };
  };
  fire(e: T): void {
    for (const l of [...this.ls]) l(e);
  }
}

export interface FakeChange {
  range: { startLineNumber: number; startColumn: number; endLineNumber: number; endColumn: number };
  text: string;
}

export class FakeModel {
  version = 1;
  disposed = false;
  edits: Array<{ range: unknown; text: string }> = [];
  stackElements = 0;
  readonly uri: { path: string; toString(): string };
  private text: string;
  private lang: string;
  private onDispose: (m: FakeModel) => void;
  private content = new Emitter<{ changes: FakeChange[]; isFlush: boolean }>();
  private willDispose = new Emitter<void>();

  constructor(path: string, text: string, lang: string, onDispose: (m: FakeModel) => void) {
    this.text = text;
    this.lang = lang;
    this.onDispose = onDispose;
    const p = path.replace(/\\/g, "/");
    const abs = p.startsWith("/") ? p : `/${p}`;
    this.uri = { path: abs, toString: () => `file://${abs}` };
  }

  getLanguageId = () => this.lang;
  getVersionId = () => this.version;
  getValue = (_eol?: number) => this.text;
  onDidChangeContent = (cb: Listener<{ changes: FakeChange[]; isFlush: boolean }>) => this.content.event(cb);
  onWillDispose = (cb: Listener<void>) => this.willDispose.event(cb);
  validateRange = <T,>(r: T): T => r;
  getWordUntilPosition = (p: { lineNumber: number; column: number }) => ({ word: "", startColumn: Math.max(1, p.column - 1), endColumn: p.column });
  pushStackElement = () => {
    this.stackElements++;
  };
  pushEditOperations = (_before: unknown, ops: Array<{ range: unknown; text: string }>) => {
    this.edits.push(...ops);
    return null;
  };
  dispose = () => {
    this.disposed = true;
    this.willDispose.fire();
    this.onDispose(this);
  };

  /** Simulates typing: replaces the text and reports the change to listeners. */
  type(changes: FakeChange[], newText: string, isFlush = false): void {
    this.text = newText;
    this.version++;
    this.content.fire({ changes, isFlush });
  }
}

export interface FakeMonaco {
  ns: typeof MonacoNs;
  models: FakeModel[];
  markers: Map<string, Array<Record<string, unknown>>>;
  providers: Record<string, Array<{ lang: string; provider: unknown }>>;
  opener: { openCodeEditor(source: unknown, resource: unknown, sel?: unknown): boolean } | null;
  createModelCalls: string[];
  addModel(path: string, text: string, lang?: string): FakeModel;
}

export function fakeMonaco(): FakeMonaco {
  const created = new Emitter<FakeModel>();
  const state: FakeMonaco = {
    ns: undefined as unknown as typeof MonacoNs,
    models: [],
    markers: new Map(),
    providers: {},
    opener: null,
    createModelCalls: [],
    addModel(path, text, lang = "systemverilog") {
      const m = new FakeModel(path, text, lang, (x) => {
        state.models = state.models.filter((y) => y !== x);
      });
      state.models.push(m);
      created.fire(m);
      return m;
    },
  };
  const reg =
    (kind: string) =>
    (lang: string, provider: unknown): MonacoNs.IDisposable => {
      (state.providers[kind] ??= []).push({ lang, provider });
      return { dispose: () => undefined };
    };
  const findByUri = (uri: { toString(): string }) => state.models.find((m) => m.uri.toString() === uri.toString()) ?? null;
  const fileUri = (p: string) => {
    const s = p.replace(/\\/g, "/");
    const abs = s.startsWith("/") ? s : `/${s}`;
    return { path: abs, toString: () => `file://${abs}` };
  };
  const ns = {
    MarkerSeverity: { Hint: 1, Info: 2, Warning: 4, Error: 8 },
    Uri: { file: fileUri },
    editor: {
      getModels: () => [...state.models],
      onDidCreateModel: (cb: Listener<FakeModel>) => created.event(cb),
      setModelMarkers: (m: FakeModel, owner: string, markers: Array<Record<string, unknown>>) => {
        state.markers.set(`${owner}:${m.uri.path}`, markers);
      },
      getModel: (uri: { toString(): string }) => findByUri(uri),
      createModel: (text: string, lang: string, uri: { path: string }) => {
        state.createModelCalls.push(uri.path);
        return state.addModel(uri.path, text, lang);
      },
      registerEditorOpener: (o: FakeMonaco["opener"]) => {
        state.opener = o;
        return { dispose: () => undefined };
      },
    },
    languages: {
      registerHoverProvider: reg("hover"),
      registerDefinitionProvider: reg("definition"),
      registerCompletionItemProvider: reg("completion"),
      registerDocumentSymbolProvider: reg("symbols"),
      registerDocumentFormattingEditProvider: reg("formatting"),
      CompletionItemKind: { Text: 18, Method: 0, Function: 1, Variable: 4, Module: 8, Keyword: 17, Snippet: 27 },
      CompletionItemInsertTextRule: { InsertAsSnippet: 4 },
      CompletionTriggerKind: { Invoke: 0, TriggerCharacter: 1 },
    },
  };
  state.ns = ns as unknown as typeof MonacoNs;
  return state;
}

/** A Monaco cancellation token that never cancels. */
export const NEVER_CANCELLED = { isCancellationRequested: false, onCancellationRequested: () => ({ dispose() {} }) } as unknown as MonacoNs.CancellationToken;
