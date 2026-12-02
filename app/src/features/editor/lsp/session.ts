// One language-server session per open project: starts it through the bridge, runs the LSP
// handshake, mirrors the host's restart/failure reports into a store (the status bar reads it),
// and hands the ready `LspClient` to whoever wants it (the Monaco binding, the outline).
//
// Crash restarts are the Rust bridge's job: it restarts the server, replays the handshake and
// the open documents, and reports `restarting` then `running`. The connection and client here
// stay in place across that.

import { createStore } from "../../../core/store.ts";
import { LspClient } from "./client.ts";
import { lspBridge } from "./bridge.ts";
import type { LspMessageEvent, LspStatusEvent } from "./bridge.ts";
import { pathToUri } from "./protocol.ts";
import { RpcConnection } from "./rpc.ts";

export type Phase = "off" | "starting" | "running" | "restarting" | "failed" | "unavailable";

export interface LspState {
  phase: Phase;
  /** Why it is failed or unavailable. */
  message: string | null;
  restarts: number;
  /** `native`, `wsl:Ubuntu`, ... */
  backend: string | null;
  /** Last lines of the server's stderr when it failed. */
  log: string[];
}

const OFF: LspState = { phase: "off", message: null, restarts: 0, backend: null, log: [] };

export const lspStore = createStore<LspState>(OFF);

interface Active {
  generation: number;
  session: number;
  conn: RpcConnection;
  client: LspClient;
  ready: boolean;
}

let generation = 0;
let active: Active | null = null;
let lastRoot: string | null = null;
/** Status reports that arrive before `lsp_start` has returned the session id. */
const early = new Map<number, LspStatusEvent>();
let listeners: Promise<void> | null = null;
let unlisten: Array<() => void> = [];
const clientListeners = new Set<(client: LspClient | null) => void>();

/** The client once the handshake is done; `null` while starting, failed or stopped. */
export function getClient(): LspClient | null {
  return active?.ready ? active.client : null;
}

/** Called with the ready client, and with `null` when it goes away. Returns an unsubscribe. */
export function onClient(cb: (client: LspClient | null) => void): () => void {
  clientListeners.add(cb);
  return () => clientListeners.delete(cb);
}

function emitClient(client: LspClient | null): void {
  for (const l of [...clientListeners]) l(client);
}

function set(patch: Partial<LspState>): void {
  lspStore.set((s) => ({ ...s, ...patch }));
}

function onMessage(e: LspMessageEvent): void {
  if (active && e.session === active.session) active.conn.handle(e.message);
}

function onStatus(e: LspStatusEvent): void {
  if (!active || e.session !== active.session) {
    early.set(e.session, e);
    if (early.size > 8) early.delete(early.keys().next().value as number);
    return;
  }
  applyStatus(active, e);
}

function applyStatus(a: Active, e: LspStatusEvent): void {
  switch (e.state) {
    case "running":
      set({ phase: a.ready ? "running" : "starting", message: null, restarts: e.restarts, log: [] });
      break;
    case "restarting":
      set({ phase: "restarting", message: "slang-server crashed and is restarting", restarts: e.restarts });
      break;
    case "failed":
    case "stopped": {
      // The host only reports `stopped` unprompted when the server went away on its own.
      const message = e.detail ?? "slang-server stopped";
      lose(a, "failed", message, e.restarts, e.log);
      break;
    }
  }
}

/** The session is over: close the connection and tell the listeners. */
function lose(a: Active, phase: Phase, message: string | null, restarts: number, log: string[]): void {
  if (active !== a) return;
  const wasReady = a.ready;
  a.ready = false;
  a.conn.close(message ?? "language server stopped");
  active = null;
  set({ phase, message, restarts, log });
  if (wasReady) emitClient(null);
}

async function ensureListeners(): Promise<void> {
  listeners ??= (async () => {
    unlisten = [await lspBridge.onMessage(onMessage), await lspBridge.onStatus(onStatus)];
  })();
  try {
    await listeners;
  } catch (e) {
    listeners = null;
    throw e;
  }
}

function describe(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * Starts (or restarts) the language server for the project at `root`. Resolves when the
 * handshake is done or has failed; failures end up in `lspStore`, never as a rejection.
 */
export async function startSession(root: string): Promise<void> {
  const mine = ++generation;
  lastRoot = root;
  await endActive();
  if (mine !== generation) return;
  set({ ...OFF, phase: "starting" });
  try {
    await ensureListeners();
    const info = await lspBridge.start(root);
    if (mine !== generation) {
      // Superseded while the server was starting; the newer start (or stop) replaces it.
      return;
    }
    const conn = new RpcConnection({ send: (m) => lspBridge.send(info.session, m) });
    const client = new LspClient(conn, { rootUri: pathToUri(root), rootPath: root, name: root.split(/[\\/]/).pop() ?? "project" });
    const a: Active = { generation: mine, session: info.session, conn, client, ready: false };
    active = a;
    set({ backend: info.backend });
    const pre = early.get(info.session);
    early.clear();
    if (pre && pre.state !== "running") applyStatus(a, pre);
    if (active !== a) return;
    try {
      await client.initialize();
    } catch (e) {
      if (active === a) lose(a, "failed", `slang-server did not start: ${describe(e)}`, 0, []);
      return;
    }
    if (active !== a || mine !== generation) return;
    a.ready = true;
    set({ phase: "running", message: null });
    emitClient(client);
  } catch (e) {
    if (mine !== generation) return;
    // `lsp_start` failed: usually slang-server is not installed.
    set({ phase: "unavailable", message: describe(e), restarts: 0, log: [] });
  }
}

async function endActive(): Promise<void> {
  const a = active;
  active = null;
  if (a) {
    const wasReady = a.ready;
    a.ready = false;
    a.conn.close("the language server session ended");
    if (wasReady) emitClient(null);
  }
  try {
    await lspBridge.stop();
  } catch {
    // Nothing running, or the host is already gone.
  }
}

/** Stops the server and its process tree. */
export async function stopSession(): Promise<void> {
  generation++;
  await endActive();
  set({ ...OFF });
}

/** Starts again with the last root (the status bar's retry). */
export async function restartSession(): Promise<void> {
  if (lastRoot) await startSession(lastRoot);
}

/** Test helper: forgets everything. */
export async function resetSession(): Promise<void> {
  generation++;
  const a = active;
  active = null;
  a?.conn.close("reset");
  for (const off of unlisten) off();
  unlisten = [];
  listeners = null;
  early.clear();
  clientListeners.clear();
  lastRoot = null;
  lspStore.set(OFF);
}
