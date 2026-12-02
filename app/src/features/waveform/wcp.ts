// A small client for Surfer's WCP (Waveform Control Protocol) as the pinned build speaks it
// (see app/scripts/surfer.lock.json). WCP is marked unstable upstream, so this is the one place
// that knows its message shapes; everything else in the app uses `WaveformControl`
// (control.ts). If a Surfer upgrade changes the protocol, fix it here and in the tests.
//
// The protocol, as observed in the pinned build and Surfer's own tests:
//   client -> {type:"greeting", version:"0", commands:[...capabilities]}   (first, always)
//   server -> {type:"greeting", version:"0", commands:[...]}
//   client -> {type:"command", command:"add_items", items:["tb.dut.count"], recursive:false}
//   server -> {type:"response", command:"add_items", ids:[3]}   or   {type:"response", command:"ack"}
//          or {type:"error", error, arguments, message}
//   server -> {type:"event", event:"waveforms_loaded", source}               (unsolicited)
// Responses carry no request id. Surfer answers commands in the order it received them, with
// exactly one response or error each, so requests are matched first-in, first-out.
//
// Timestamps are plain JSON numbers in ticks of the waveform's own timescale.

export const WCP_VERSION = "0";

/**
 * Capabilities we announce. `waveforms_loaded` makes Surfer report finished loads. Other features
 * add theirs with `registerCapability` before a viewer starts (3F announces `goto_declaration`,
 * `add_drivers` and `add_loads`, which put those entries in Surfer's signal context menu).
 */
export const CLIENT_CAPABILITIES: string[] = ["waveforms_loaded"];

export function registerCapability(name: string): void {
  if (!CLIENT_CAPABILITIES.includes(name)) CLIENT_CAPABILITIES.push(name);
}

export type WcpCommand =
  | { command: "get_item_list" }
  | { command: "get_item_info"; ids: number[] }
  | { command: "add_items"; items: string[]; recursive: boolean }
  | { command: "remove_items"; ids: number[] }
  | { command: "focus_item"; id: number }
  | { command: "clear" }
  | { command: "reload" }
  | { command: "load"; source: string }
  | { command: "set_cursor"; timestamp: number }
  | { command: "set_viewport_to"; timestamp: number }
  | { command: "set_viewport_range"; start: number; end: number }
  | { command: "zoom_to_fit"; viewport_idx: number };

export type WcpClientMessage = { type: "greeting"; version: string; commands: string[] } | ({ type: "command" } & WcpCommand);

export interface WcpResponse {
  /** `ack`, or the command that produced the payload (`add_items`, `get_item_list`, ...). */
  command: string;
  ids?: number[];
  results?: { name: string; type: string; id: number }[];
}

export interface WcpEvent {
  event: string;
  source?: string;
  [key: string]: unknown;
}

/** The server reported an error for a command. */
export class WcpError extends Error {
  readonly error: string;
  readonly args: string[];
  constructor(error: string, args: string[], message: string) {
    super(message || error);
    this.name = "WcpError";
    this.error = error;
    this.args = args;
  }
}

interface Pending {
  resolve: (r: WcpResponse) => void;
  reject: (e: Error) => void;
  /** The request timed out: its answer, when it comes, is read and dropped. */
  abandoned: boolean;
  timer: ReturnType<typeof setTimeout> | null;
}

const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

/** Timestamps are JSON numbers; refuse what a number cannot hold exactly. */
export function toTimestamp(t: number | bigint): number {
  const n = typeof t === "bigint" ? Number(t) : t;
  if (!Number.isFinite(n) || !Number.isSafeInteger(n) || n < 0) {
    throw new RangeError(`time ${String(t)} is not a whole, non-negative number of ticks that fits in 2^53`);
  }
  return n;
}

export class WcpSession {
  private readonly pending: Pending[] = [];
  private greeting: { resolve: () => void; reject: (e: Error) => void } | null = null;
  private readonly eventListeners = new Set<(e: WcpEvent) => void>();
  private closed: Error | null = null;

  private readonly send: (message: WcpClientMessage) => void;
  private readonly timeoutMs: number;

  constructor(send: (message: WcpClientMessage) => void, timeoutMs = 15000) {
    this.send = send;
    this.timeoutMs = timeoutMs;
  }

  /** Sends our greeting and resolves when the server has answered it. */
  greet(): Promise<void> {
    if (this.closed) return Promise.reject(this.closed);
    return new Promise((resolve, reject) => {
      this.greeting = { resolve, reject };
      this.send({ type: "greeting", version: WCP_VERSION, commands: CLIENT_CAPABILITIES });
    });
  }

  /** Sends a command. Resolves with the server's response, rejects with `WcpError` or on timeout. */
  request(command: WcpCommand): Promise<WcpResponse> {
    if (this.closed) return Promise.reject(this.closed);
    return new Promise((resolve, reject) => {
      const entry: Pending = { resolve, reject, abandoned: false, timer: null };
      entry.timer = setTimeout(() => {
        entry.abandoned = true;
        entry.timer = null;
        reject(new Error(`Surfer did not answer "${command.command}" within ${this.timeoutMs / 1000} s`));
      }, this.timeoutMs);
      this.pending.push(entry);
      try {
        this.send({ type: "command", ...command });
      } catch (e) {
        this.pending.splice(this.pending.indexOf(entry), 1);
        if (entry.timer) clearTimeout(entry.timer);
        reject(e instanceof Error ? e : new Error(String(e)));
      }
    });
  }

  /** Subscribes to unsolicited events (`waveforms_loaded`). */
  onEvent(cb: (e: WcpEvent) => void): () => void {
    this.eventListeners.add(cb);
    return () => this.eventListeners.delete(cb);
  }

  /** Feeds one message from the server. Unknown shapes are ignored. */
  receive(message: unknown): void {
    if (!isRecord(message) || typeof message["type"] !== "string") return;
    switch (message["type"]) {
      case "greeting": {
        const g = this.greeting;
        this.greeting = null;
        g?.resolve();
        return;
      }
      case "response": {
        const entry = this.takePending();
        if (entry) entry.resolve(message as unknown as WcpResponse);
        return;
      }
      case "error": {
        const error = String(message["error"] ?? "error");
        const text = String(message["message"] ?? "");
        const args = Array.isArray(message["arguments"]) ? message["arguments"].map(String) : [];
        // An error before the greeting was accepted belongs to the greeting.
        if (this.greeting) {
          const g = this.greeting;
          this.greeting = null;
          g.reject(new WcpError(error, args, text));
          return;
        }
        this.takePending()?.reject(new WcpError(error, args, text));
        return;
      }
      case "event": {
        for (const l of [...this.eventListeners]) l(message as unknown as WcpEvent);
        return;
      }
      default:
        return;
    }
  }

  /** Rejects everything outstanding (the viewer went away). Later requests reject at once. */
  close(reason: Error): void {
    this.closed = reason;
    this.greeting?.reject(reason);
    this.greeting = null;
    for (const p of this.pending.splice(0)) {
      if (p.timer) clearTimeout(p.timer);
      if (!p.abandoned) p.reject(reason);
    }
    this.eventListeners.clear();
  }

  /** The oldest request still waiting, skipping (and discarding) timed-out ones that this answers. */
  private takePending(): Pending | null {
    const entry = this.pending.shift();
    if (!entry) return null;
    if (entry.timer) clearTimeout(entry.timer);
    return entry.abandoned ? null : entry;
  }
}
