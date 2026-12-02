// A small Language Server Protocol client: the handshake, document synchronisation and the four
// requests the editor makes (hover, definition, completion, document symbols). It knows
// nothing about Monaco, React or Tauri; it talks to a `RpcConnection`.
//
// Why not `monaco-languageclient`: it replaces Monaco with the `@codingame/monaco-vscode-*`
// packages and brings the VS Code services layer, a large change to a bundle that uses
// plain `monaco-editor`. What the editor needs from LSP is small and written out here.

import type {
  CompletionItem,
  CompletionList,
  Diagnostic,
  DocumentSymbol,
  Hover,
  Location,
  LocationLink,
  Position,
  ServerCapabilities,
  SymbolInformation,
  TextDocumentContentChangeEvent,
} from "./protocol.ts";
import { syncKind } from "./protocol.ts";
import { ERR, RpcConnection, RpcError } from "./rpc.ts";
import type { RequestOptions } from "./rpc.ts";

export interface ClientOptions {
  /** Project root as a `file:` URI and as a host path. */
  rootUri: string;
  rootPath: string;
  name?: string;
  /** Milliseconds for `initialize`; slang-server parses the project first. */
  initTimeoutMs?: number;
}

export type DiagnosticsListener = (uri: string, diagnostics: Diagnostic[]) => void;
export type LogListener = (level: "error" | "warning" | "info" | "log", message: string) => void;

/** What this client tells the server it can do. Kept small and truthful. */
export function clientCapabilities(): Record<string, unknown> {
  return {
    general: { positionEncodings: ["utf-16"] },
    workspace: { workspaceFolders: true, configuration: true },
    window: { workDoneProgress: false, showMessage: { messageActionItem: { additionalPropertiesSupport: false } } },
    textDocument: {
      synchronization: { dynamicRegistration: false, didSave: true, willSave: false, willSaveWaitUntil: false },
      publishDiagnostics: { relatedInformation: false, versionSupport: true, tagSupport: { valueSet: [1, 2] } },
      hover: { dynamicRegistration: false, contentFormat: ["markdown", "plaintext"] },
      definition: { dynamicRegistration: false, linkSupport: true },
      completion: {
        dynamicRegistration: false,
        contextSupport: true,
        completionItem: {
          snippetSupport: true,
          documentationFormat: ["markdown", "plaintext"],
          labelDetailsSupport: true,
        },
      },
      documentSymbol: { dynamicRegistration: false, hierarchicalDocumentSymbolSupport: true },
    },
  };
}

export class LspClient {
  readonly conn: RpcConnection;
  capabilities: ServerCapabilities | null = null;
  private diagnosticsListeners = new Set<DiagnosticsListener>();
  private logListeners = new Set<LogListener>();
  private opened = new Map<string, number>();
  private readonly options: ClientOptions;

  constructor(conn: RpcConnection, options: ClientOptions) {
    this.conn = conn;
    this.options = options;
    conn.onNotification("textDocument/publishDiagnostics", (params) => {
      const p = params as { uri?: string; diagnostics?: Diagnostic[] } | null;
      if (!p || typeof p.uri !== "string") return;
      for (const l of [...this.diagnosticsListeners]) l(p.uri, Array.isArray(p.diagnostics) ? p.diagnostics : []);
    });
    const log = (level: "error" | "warning" | "info" | "log") => (params: unknown) => {
      const p = params as { message?: string; type?: number } | null;
      if (p?.message) for (const l of [...this.logListeners]) l(levelOf(p.type, level), p.message);
    };
    conn.onNotification("window/showMessage", log("info"));
    conn.onNotification("window/logMessage", log("log"));
    // Requests a server makes of its client. Answer them all truthfully and minimally.
    conn.onRequest("workspace/configuration", (params) => {
      const items = (params as { items?: unknown[] } | null)?.items;
      return Array.isArray(items) ? items.map(() => null) : [];
    });
    conn.onRequest("workspace/workspaceFolders", () => [{ uri: options.rootUri, name: options.name ?? "project" }]);
    conn.onRequest("client/registerCapability", () => null);
    conn.onRequest("client/unregisterCapability", () => null);
    conn.onRequest("window/workDoneProgress/create", () => null);
    conn.onRequest("workspace/diagnostic/refresh", () => null);
  }

  /** The handshake. Resolves with the server's capabilities. */
  async initialize(): Promise<ServerCapabilities> {
    const result = await this.conn.request<{ capabilities?: ServerCapabilities }>(
      "initialize",
      {
        processId: null,
        clientInfo: { name: "IndieSilicon Studio" },
        locale: "en",
        rootUri: this.options.rootUri,
        rootPath: this.options.rootPath,
        workspaceFolders: [{ uri: this.options.rootUri, name: this.options.name ?? "project" }],
        capabilities: clientCapabilities(),
        initializationOptions: null,
      },
      { timeoutMs: this.options.initTimeoutMs ?? 60_000 },
    );
    this.capabilities = result?.capabilities ?? {};
    this.conn.notify("initialized", {});
    return this.capabilities;
  }

  onDiagnostics(cb: DiagnosticsListener): () => void {
    this.diagnosticsListeners.add(cb);
    return () => this.diagnosticsListeners.delete(cb);
  }

  onLog(cb: LogListener): () => void {
    this.logListeners.add(cb);
    return () => this.logListeners.delete(cb);
  }

  // ---- document synchronisation ----------------------------------------------------------

  isOpen(uri: string): boolean {
    return this.opened.has(uri);
  }

  didOpen(uri: string, languageId: string, version: number, text: string): void {
    if (this.opened.has(uri)) return;
    this.opened.set(uri, version);
    this.conn.notify("textDocument/didOpen", { textDocument: { uri, languageId, version, text } });
  }

  /**
   * Sends a change. With a server that only does full sync the whole text is sent instead of
   * the edits (`fullText` is called only then).
   */
  didChange(uri: string, version: number, changes: TextDocumentContentChangeEvent[], fullText: () => string): void {
    if (!this.opened.has(uri)) return;
    this.opened.set(uri, version);
    const kind = syncKind(this.capabilities);
    if (kind === 0) return;
    const contentChanges = kind === 1 ? [{ text: fullText() }] : changes;
    this.conn.notify("textDocument/didChange", { textDocument: { uri, version }, contentChanges });
  }

  didSave(uri: string, text: string): void {
    if (!this.opened.has(uri)) return;
    this.conn.notify("textDocument/didSave", { textDocument: { uri }, text });
  }

  didClose(uri: string): void {
    if (!this.opened.delete(uri)) return;
    this.conn.notify("textDocument/didClose", { textDocument: { uri } });
  }

  // ---- requests ---------------------------------------------------------------------------

  private supports(key: keyof ServerCapabilities): boolean {
    const v = this.capabilities?.[key];
    return v !== undefined && v !== false && v !== null;
  }

  async hover(uri: string, position: Position, opts?: RequestOptions): Promise<Hover | null> {
    if (!this.supports("hoverProvider")) return null;
    return this.ask<Hover | null>("textDocument/hover", { textDocument: { uri }, position }, opts);
  }

  async definition(uri: string, position: Position, opts?: RequestOptions): Promise<Location | Location[] | LocationLink[] | null> {
    if (!this.supports("definitionProvider")) return null;
    return this.ask("textDocument/definition", { textDocument: { uri }, position }, opts);
  }

  /** `triggerCharacter` is set when the user typed one of the server's trigger characters. */
  async completion(uri: string, position: Position, triggerCharacter?: string, opts?: RequestOptions): Promise<CompletionItem[] & { incomplete?: boolean }> {
    if (!this.supports("completionProvider")) return [];
    const context = triggerCharacter ? { triggerKind: 2, triggerCharacter } : { triggerKind: 1 };
    const r = await this.ask<CompletionItem[] | CompletionList | null>("textDocument/completion", { textDocument: { uri }, position, context }, opts);
    if (!r) return [];
    if (Array.isArray(r)) return r;
    return Object.assign([...r.items], { incomplete: r.isIncomplete });
  }

  async documentSymbols(uri: string, opts?: RequestOptions): Promise<Array<DocumentSymbol | SymbolInformation>> {
    if (!this.supports("documentSymbolProvider")) return [];
    const r = await this.ask<Array<DocumentSymbol | SymbolInformation> | null>("textDocument/documentSymbol", { textDocument: { uri } }, opts);
    return r ?? [];
  }

  /**
   * Requests fail quietly with `null` when the server is restarting (the bridge answers
   * -32002) or a newer request replaced this one; real failures propagate.
   */
  private async ask<T>(method: string, params: unknown, opts?: RequestOptions): Promise<T> {
    try {
      return await this.conn.request<T>(method, params, opts);
    } catch (e) {
      if (e instanceof RpcError && (e.code === ERR.serverNotReady || e.code === ERR.requestCancelled || e.code === ERR.closed)) {
        return null as T;
      }
      throw e;
    }
  }
}

function levelOf(type: number | undefined, fallback: "error" | "warning" | "info" | "log") {
  switch (type) {
    case 1:
      return "error";
    case 2:
      return "warning";
    case 3:
      return "info";
    case 4:
      return "log";
    default:
      return fallback;
  }
}
