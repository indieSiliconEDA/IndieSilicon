// JSON-RPC 2.0 as the Language Server Protocol uses it, over any transport that can carry one
// message at a time. The real transport is Tauri IPC (`bridge.ts`); tests plug in a fake.
//
// The connection owns request ids, answers server-initiated requests, and fails every pending
// request when it is closed (a crashed or replaced server must not leave a promise hanging).

export interface RpcMessage {
  jsonrpc?: "2.0";
  id?: number | string | null;
  method?: string;
  params?: unknown;
  result?: unknown;
  error?: { code: number; message: string; data?: unknown };
}

export interface Transport {
  /** Sends one message. A rejection fails the request that caused it. */
  send(message: RpcMessage): void | Promise<void>;
}

/** An error response from the server, or a local failure with the same shape. */
export class RpcError extends Error {
  readonly code: number;
  readonly data?: unknown;
  constructor(code: number, message: string, data?: unknown) {
    super(message);
    this.name = "RpcError";
    this.code = code;
    this.data = data;
  }
}

export const ERR = {
  methodNotFound: -32601,
  internal: -32603,
  /** The server is restarting after a crash (the bridge answers with this). */
  serverNotReady: -32002,
  requestCancelled: -32800,
  /** Local: no answer in time. */
  timeout: -32001,
  /** Local: the connection closed first. */
  closed: -32099,
} as const;

interface Pending {
  resolve: (v: unknown) => void;
  reject: (e: Error) => void;
  timer: ReturnType<typeof setTimeout> | null;
  method: string;
}

export interface RequestOptions {
  /** Milliseconds; defaults to the connection's. 0 waits forever. */
  timeoutMs?: number;
  /** Aborting sends `$/cancelRequest` and rejects with `requestCancelled`. */
  signal?: AbortSignal;
}

type NotificationHandler = (params: unknown) => void;
type RequestHandler = (params: unknown) => unknown | Promise<unknown>;

export class RpcConnection {
  private nextId = 1;
  private readonly pending = new Map<number | string, Pending>();
  private readonly notifications = new Map<string, NotificationHandler[]>();
  private readonly requests = new Map<string, RequestHandler>();
  private closedWith: Error | null = null;
  private readonly defaultTimeout: number;
  private readonly transport: Transport;

  constructor(transport: Transport, options: { timeoutMs?: number } = {}) {
    this.transport = transport;
    this.defaultTimeout = options.timeoutMs ?? 10_000;
  }

  get closed(): boolean {
    return this.closedWith !== null;
  }

  get pendingCount(): number {
    return this.pending.size;
  }

  onNotification(method: string, handler: NotificationHandler): void {
    const list = this.notifications.get(method) ?? [];
    list.push(handler);
    this.notifications.set(method, list);
  }

  /** Answers server requests of `method`. Unregistered methods get `methodNotFound`. */
  onRequest(method: string, handler: RequestHandler): void {
    this.requests.set(method, handler);
  }

  request<T = unknown>(method: string, params?: unknown, options: RequestOptions = {}): Promise<T> {
    if (this.closedWith) return Promise.reject(this.closedWith);
    const id = this.nextId++;
    const timeoutMs = options.timeoutMs ?? this.defaultTimeout;
    return new Promise<T>((resolve, reject) => {
      const entry: Pending = {
        resolve: resolve as (v: unknown) => void,
        reject,
        timer: null,
        method,
      };
      const fail = (e: Error) => {
        if (!this.pending.delete(id)) return;
        if (entry.timer) clearTimeout(entry.timer);
        reject(e);
      };
      if (timeoutMs > 0) {
        entry.timer = setTimeout(() => {
          fail(new RpcError(ERR.timeout, `${method} timed out after ${timeoutMs} ms`));
          this.sendQuietly({ jsonrpc: "2.0", method: "$/cancelRequest", params: { id } });
        }, timeoutMs);
      }
      const { signal } = options;
      if (signal?.aborted) {
        if (entry.timer) clearTimeout(entry.timer);
        reject(new RpcError(ERR.requestCancelled, `${method} was cancelled`));
        return;
      }
      this.pending.set(id, entry);
      signal?.addEventListener(
        "abort",
        () => {
          const was = this.pending.has(id);
          fail(new RpcError(ERR.requestCancelled, `${method} was cancelled`));
          if (was) this.sendQuietly({ jsonrpc: "2.0", method: "$/cancelRequest", params: { id } });
        },
        { once: true },
      );
      this.deliver({ jsonrpc: "2.0", id, method, params }, (e) => fail(e));
    });
  }

  notify(method: string, params?: unknown): void {
    if (this.closedWith) return;
    this.sendQuietly({ jsonrpc: "2.0", method, params });
  }

  /** Feeds one message from the server in. */
  handle(message: RpcMessage): void {
    if (this.closedWith) return;
    const isMethod = typeof message.method === "string";
    if (!isMethod && message.id !== undefined && message.id !== null) {
      const entry = this.pending.get(message.id);
      if (!entry) return; // late answer to a request that timed out or was cancelled
      this.pending.delete(message.id);
      if (entry.timer) clearTimeout(entry.timer);
      if (message.error) entry.reject(new RpcError(message.error.code, message.error.message, message.error.data));
      else entry.resolve(message.result ?? null);
      return;
    }
    if (!isMethod) return;
    const method = message.method as string;
    if (message.id !== undefined && message.id !== null) {
      void this.answer(message.id, method, message.params);
      return;
    }
    for (const h of this.notifications.get(method) ?? []) {
      try {
        h(message.params);
      } catch {
        // One broken listener must not stop the others or the message pump.
      }
    }
  }

  /** Rejects everything pending and refuses further traffic. Idempotent. */
  close(reason = "the language server connection closed"): void {
    if (this.closedWith) return;
    this.closedWith = new RpcError(ERR.closed, reason);
    for (const [, p] of this.pending) {
      if (p.timer) clearTimeout(p.timer);
      p.reject(this.closedWith);
    }
    this.pending.clear();
  }

  private async answer(id: number | string, method: string, params: unknown): Promise<void> {
    const handler = this.requests.get(method);
    if (!handler) {
      this.sendQuietly({ jsonrpc: "2.0", id, error: { code: ERR.methodNotFound, message: `${method} is not supported by this client` } });
      return;
    }
    try {
      const result = await handler(params);
      this.sendQuietly({ jsonrpc: "2.0", id, result: result ?? null });
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      this.sendQuietly({ jsonrpc: "2.0", id, error: { code: ERR.internal, message } });
    }
  }

  private deliver(message: RpcMessage, onError: (e: Error) => void): void {
    try {
      const r = this.transport.send(message);
      if (r && typeof (r as Promise<void>).then === "function") {
        (r as Promise<void>).catch((e: unknown) => onError(e instanceof Error ? e : new Error(String(e))));
      }
    } catch (e) {
      onError(e instanceof Error ? e : new Error(String(e)));
    }
  }

  private sendQuietly(message: RpcMessage): void {
    this.deliver(message, () => undefined);
  }
}
