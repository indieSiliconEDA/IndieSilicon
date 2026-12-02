// The control API for one embedded Surfer viewer. It is the only thing the rest of the app uses
// to drive a viewer; the unstable parts (WCP in wcp.ts, the host page's postMessage protocol in
// public/surfer/index.html) stay behind it.
//
// Times are whole ticks of the loaded file's own timescale (`WaveformFile.timescale` says how long
// a tick is; time.ts converts "200ns" to ticks).

import { WcpSession, toTimestamp } from "./wcp.ts";
import type { WcpClientMessage, WcpCommand, WcpEvent } from "./wcp.ts";

export type { WcpEvent } from "./wcp.ts";

/** The namespace on every message between the app and the host page. */
export const HOST_NS = "indie-surfer";

export type KeepMode = "Clear" | "KeepAvailable" | "KeepAll";

/** Messages the app sends to the host page. */
export type ToHost =
  | { kind: "hello" }
  | { kind: "wcp"; payload: WcpClientMessage }
  | { kind: "load"; url: string; keep: KeepMode }
  | { kind: "inject"; payload: string };

/** Messages the host page sends back. */
export type FromHost = { kind: "ready" } | { kind: "wcp"; payload: unknown } | { kind: "error"; message: string };

/** How messages reach the host page. The real one wraps an iframe; tests use a fake. */
export interface HostTransport {
  post(message: ToHost): void;
  /** Returns an unsubscribe. */
  subscribe(listener: (message: FromHost) => void): () => void;
}

export interface WaveformControl {
  /** Resolves when the viewer has started and greeted us. Rejects if it never does. */
  readonly ready: Promise<void>;
  /** Loads a waveform from `url` (replacing the view). Resolves when Surfer reports it loaded. */
  load(url: string, keep?: KeepMode): Promise<void>;
  /** Adds signals by hierarchical name (`tb.dut.count`; a scope name adds its signals). Resolves with the new item ids. */
  addSignals(names: string[]): Promise<number[]>;
  /** Puts the cursor at a time, in ticks of the file's timescale. */
  setCursor(ticks: number | bigint): Promise<void>;
  /** Zooms to the time range, in ticks. */
  zoomTo(start: number | bigint, end: number | bigint): Promise<void>;
  /** Centres the view on a time without changing the zoom. */
  scrollTo(ticks: number | bigint): Promise<void>;
  zoomToFit(): Promise<void>;
  /** Reads the file again (a rerun rewrote it) and keeps the signals that are shown. */
  reload(): Promise<void>;
  /** Removes every signal from the view. */
  clear(): Promise<void>;
  /** Subscribes to Surfer's unsolicited events (`goto_declaration`, ...). Returns an unsubscribe. */
  onEvent(listener: (event: WcpEvent) => void): () => void;
  /** Stops listening and rejects anything outstanding. Does not touch the iframe. */
  dispose(): void;
}

export interface ControlOptions {
  /** How long to wait for the viewer to start, for a file to load, and for a command's answer. */
  readyTimeoutMs?: number;
  loadTimeoutMs?: number;
  commandTimeoutMs?: number;
}

function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: Error) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  // A rejection nobody awaits yet must not surface as an unhandled rejection.
  promise.catch(() => undefined);
  return { promise, resolve, reject };
}

interface PendingLoad {
  url: string;
  resolve: () => void;
  reject: (e: Error) => void;
  timer: ReturnType<typeof setTimeout>;
}

export function createControl(transport: HostTransport, options: ControlOptions = {}): WaveformControl {
  const readyTimeoutMs = options.readyTimeoutMs ?? 30000;
  const loadTimeoutMs = options.loadTimeoutMs ?? 120000;
  const session = new WcpSession((m) => transport.post({ kind: "wcp", payload: m }), options.commandTimeoutMs ?? 15000);

  const ready = deferred<void>();
  let currentUrl: string | null = null;
  let pendingLoad: PendingLoad | null = null;
  let disposed = false;
  let greeted = false;

  const settleLoad = (error?: Error) => {
    const p = pendingLoad;
    if (!p) return;
    pendingLoad = null;
    clearTimeout(p.timer);
    if (error) p.reject(error);
    else p.resolve();
  };

  const readyTimer = setTimeout(() => ready.reject(new Error("The waveform viewer did not start")), readyTimeoutMs);

  const offEvents = session.onEvent((e: WcpEvent) => {
    if (e.event === "waveforms_loaded") settleLoad();
  });

  const unsubscribe = transport.subscribe((m) => {
    if (disposed) return;
    switch (m.kind) {
      case "ready":
        // The host page is up and Surfer's WCP server is listening: greet it (once).
        if (greeted) return;
        greeted = true;
        session.greet().then(
          () => {
            clearTimeout(readyTimer);
            ready.resolve();
          },
          (e: unknown) => {
            clearTimeout(readyTimer);
            ready.reject(e instanceof Error ? e : new Error(String(e)));
          },
        );
        return;
      case "wcp":
        session.receive(m.payload);
        return;
      case "error": {
        const e = new Error(m.message);
        settleLoad(e);
        ready.reject(e);
        return;
      }
    }
  });

  // If the host page started before we listened, this makes it say "ready" again.
  transport.post({ kind: "hello" });

  const command = async (c: WcpCommand) => {
    await ready.promise;
    return session.request(c);
  };

  const control: WaveformControl = {
    ready: ready.promise,

    async load(url, keep = "Clear") {
      await ready.promise;
      settleLoad(new Error("superseded by another load"));
      const done = new Promise<void>((resolve, reject) => {
        const timer = setTimeout(() => {
          pendingLoad = null;
          reject(new Error(`The waveform did not finish loading within ${loadTimeoutMs / 1000} s: ${url}`));
        }, loadTimeoutMs);
        pendingLoad = { url, resolve, reject, timer };
      });
      done.catch(() => undefined);
      currentUrl = url;
      transport.post({ kind: "load", url, keep });
      await done;
    },

    async addSignals(names) {
      if (names.length === 0) return [];
      const r = await command({ command: "add_items", items: names, recursive: false });
      return r.ids ?? [];
    },

    async setCursor(ticks) {
      await command({ command: "set_cursor", timestamp: toTimestamp(ticks) });
    },

    async zoomTo(start, end) {
      const a = toTimestamp(start);
      const b = toTimestamp(end);
      if (b <= a) throw new RangeError("zoomTo needs end > start");
      await command({ command: "set_viewport_range", start: a, end: b });
    },

    async scrollTo(ticks) {
      await command({ command: "set_viewport_to", timestamp: toTimestamp(ticks) });
    },

    async zoomToFit() {
      await command({ command: "zoom_to_fit", viewport_idx: 0 });
    },

    async reload() {
      if (!currentUrl) throw new Error("no waveform is loaded");
      // Surfer's own `reload` command only works for files it opened itself; loading the URL
      // again with KeepAll re-fetches it and keeps the signals on screen.
      await control.load(currentUrl, "KeepAll");
    },

    async clear() {
      await command({ command: "clear" });
    },

    onEvent(listener) {
      return session.onEvent(listener);
    },

    dispose() {
      if (disposed) return;
      disposed = true;
      clearTimeout(readyTimer);
      unsubscribe();
      offEvents();
      const gone = new Error("the waveform viewer was closed");
      settleLoad(gone);
      session.close(gone);
      ready.reject(gone);
    },
  };
  return control;
}

/** The real transport: an iframe showing public/surfer/index.html. */
export function iframeTransport(iframe: HTMLIFrameElement, target: Window = window): HostTransport {
  return {
    post(message) {
      iframe.contentWindow?.postMessage({ ns: HOST_NS, ...message }, "*");
    },
    subscribe(listener) {
      const onMessage = (event: MessageEvent) => {
        // Only our own iframe; its page is same-origin with the app.
        if (event.source !== iframe.contentWindow) return;
        const d: unknown = event.data;
        if (typeof d !== "object" || d === null || (d as { ns?: unknown }).ns !== HOST_NS) return;
        listener(d as FromHost);
      };
      target.addEventListener("message", onMessage);
      return () => target.removeEventListener("message", onMessage);
    },
  };
}
