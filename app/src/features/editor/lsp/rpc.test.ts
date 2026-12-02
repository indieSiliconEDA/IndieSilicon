// The transport layer: JSON-RPC over a mocked transport.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ERR, RpcConnection, RpcError } from "./rpc.ts";
import type { RpcMessage } from "./rpc.ts";

function setup(opts: { timeoutMs?: number; failSend?: boolean } = {}) {
  const sent: RpcMessage[] = [];
  const conn = new RpcConnection(
    {
      send: (m) => {
        if (opts.failSend) return Promise.reject(new Error("ipc down"));
        sent.push(m);
      },
    },
    { timeoutMs: opts.timeoutMs ?? 1000 },
  );
  return { conn, sent };
}

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("requests", () => {
  it("sends numbered requests and resolves them by id, in any order", async () => {
    const { conn, sent } = setup();
    const a = conn.request("a", { x: 1 });
    const b = conn.request("b");
    expect(sent.map((m) => [m.id, m.method])).toEqual([
      [1, "a"],
      [2, "b"],
    ]);
    conn.handle({ jsonrpc: "2.0", id: 2, result: "two" });
    conn.handle({ jsonrpc: "2.0", id: 1, result: "one" });
    await expect(a).resolves.toBe("one");
    await expect(b).resolves.toBe("two");
    expect(conn.pendingCount).toBe(0);
  });

  it("turns an error response into an RpcError with the server's code", async () => {
    const { conn } = setup();
    const p = conn.request("x");
    conn.handle({ jsonrpc: "2.0", id: 1, error: { code: -32002, message: "restarting", data: { why: 1 } } });
    await expect(p).rejects.toMatchObject({ name: "RpcError", code: -32002, message: "restarting", data: { why: 1 } });
  });

  it("times out, tells the server to cancel, and ignores a late answer", async () => {
    const { conn, sent } = setup({ timeoutMs: 500 });
    const p = conn.request("slow");
    const caught = p.catch((e: unknown) => e);
    await vi.advanceTimersByTimeAsync(501);
    const err = await caught;
    expect(err).toBeInstanceOf(RpcError);
    expect((err as RpcError).code).toBe(ERR.timeout);
    expect(sent.at(-1)).toMatchObject({ method: "$/cancelRequest", params: { id: 1 } });
    conn.handle({ jsonrpc: "2.0", id: 1, result: "late" }); // must not throw or resurrect anything
    expect(conn.pendingCount).toBe(0);
  });

  it("aborts with $/cancelRequest when the signal fires", async () => {
    const { conn, sent } = setup();
    const ac = new AbortController();
    const p = conn.request("hover", {}, { signal: ac.signal });
    const caught = p.catch((e: unknown) => e);
    ac.abort();
    expect(((await caught) as RpcError).code).toBe(ERR.requestCancelled);
    expect(sent.at(-1)).toMatchObject({ method: "$/cancelRequest", params: { id: 1 } });
  });

  it("does not send a request whose signal is already aborted", async () => {
    const { conn, sent } = setup();
    const ac = new AbortController();
    ac.abort();
    await expect(conn.request("x", {}, { signal: ac.signal })).rejects.toMatchObject({ code: ERR.requestCancelled });
    expect(sent).toHaveLength(0);
  });

  it("fails the request when the transport cannot send", async () => {
    const { conn } = setup({ failSend: true });
    await expect(conn.request("x")).rejects.toThrow("ipc down");
    expect(conn.pendingCount).toBe(0);
  });

  it("rejects everything pending when closed, and refuses new requests", async () => {
    const { conn } = setup();
    const a = conn.request("a");
    const b = conn.request("b");
    conn.close("server crashed");
    await expect(a).rejects.toMatchObject({ code: ERR.closed, message: "server crashed" });
    await expect(b).rejects.toMatchObject({ code: ERR.closed });
    await expect(conn.request("c")).rejects.toMatchObject({ code: ERR.closed });
    expect(conn.closed).toBe(true);
    conn.close(); // idempotent
  });

  it("an answer without a matching request is dropped", () => {
    const { conn } = setup();
    expect(() => conn.handle({ jsonrpc: "2.0", id: 99, result: 1 })).not.toThrow();
  });
});

describe("notifications and server requests", () => {
  it("delivers notifications to every listener, surviving one that throws", () => {
    const { conn } = setup();
    const seen: unknown[] = [];
    conn.onNotification("m", () => {
      throw new Error("bad listener");
    });
    conn.onNotification("m", (p) => seen.push(p));
    conn.handle({ jsonrpc: "2.0", method: "m", params: { a: 1 } });
    expect(seen).toEqual([{ a: 1 }]);
  });

  it("answers server requests with the handler's result (null when it returns nothing)", async () => {
    const { conn, sent } = setup();
    conn.onRequest("workspace/configuration", () => [null]);
    conn.onRequest("client/registerCapability", () => undefined);
    conn.handle({ jsonrpc: "2.0", id: "s1", method: "workspace/configuration", params: {} });
    conn.handle({ jsonrpc: "2.0", id: 7, method: "client/registerCapability", params: {} });
    await vi.advanceTimersByTimeAsync(0);
    expect(sent).toContainEqual({ jsonrpc: "2.0", id: "s1", result: [null] });
    expect(sent).toContainEqual({ jsonrpc: "2.0", id: 7, result: null });
  });

  it("answers an unknown server request with methodNotFound, never silence", async () => {
    const { conn, sent } = setup();
    conn.handle({ jsonrpc: "2.0", id: 3, method: "custom/thing" });
    await vi.advanceTimersByTimeAsync(0);
    expect(sent[0]).toMatchObject({ id: 3, error: { code: ERR.methodNotFound } });
  });

  it("reports a throwing request handler as an internal error", async () => {
    const { conn, sent } = setup();
    conn.onRequest("boom", () => {
      throw new Error("kaput");
    });
    conn.handle({ jsonrpc: "2.0", id: 4, method: "boom" });
    await vi.advanceTimersByTimeAsync(0);
    expect(sent[0]).toMatchObject({ id: 4, error: { code: ERR.internal, message: "kaput" } });
  });

  it("notify sends no id and is ignored once closed", () => {
    const { conn, sent } = setup();
    conn.notify("initialized", {});
    expect(sent[0]).toEqual({ jsonrpc: "2.0", method: "initialized", params: {} });
    conn.close();
    conn.notify("later");
    expect(sent).toHaveLength(1);
  });
});
