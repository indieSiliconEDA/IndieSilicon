// The session manager and the client, against a fake host that plays slang-server.

import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { setLspBridge } from "./bridge.ts";
import type { LspClient } from "./client.ts";
import { getClient, lspStore, onClient, resetSession, restartSession, startSession, stopSession } from "./session.ts";
import { FakeHost, flush } from "./testkit.ts";

let host: FakeHost;

beforeEach(() => {
  host = new FakeHost();
  setLspBridge(host);
});

afterEach(async () => {
  await resetSession();
});

describe("starting", () => {
  it("runs the handshake with the project root and ends up running", async () => {
    const seen: Array<LspClient | null> = [];
    onClient((c) => seen.push(c));
    await startSession("F:/Projects/my chip");
    const init = host.sentMethods("initialize")[0]!;
    expect(init.params).toMatchObject({
      rootUri: "file:///f%3A/Projects/my%20chip",
      rootPath: "F:/Projects/my chip",
      workspaceFolders: [{ uri: "file:///f%3A/Projects/my%20chip" }],
    });
    expect(host.sentMethods("initialized")).toHaveLength(1);
    expect(lspStore.get()).toMatchObject({ phase: "running", backend: "native" });
    expect(getClient()).not.toBeNull();
    expect(seen).toEqual([getClient()]);
    expect(getClient()!.capabilities).toMatchObject({ hoverProvider: true });
  });

  it("reports an unavailable server (not installed) with the reason, and can retry", async () => {
    host.startError = "tool 'slang-server' not found";
    await startSession("C:/p");
    expect(lspStore.get()).toMatchObject({ phase: "unavailable", message: "tool 'slang-server' not found" });
    expect(getClient()).toBeNull();
    host.startError = null;
    await restartSession();
    expect(lspStore.get().phase).toBe("running");
  });

  it("fails when the handshake gets an error", async () => {
    host.handlers.clear();
    host.capabilities = {};
    const original = host.send.bind(host);
    host.send = async (s, m) => {
      if (m.method === "initialize") {
        host.sent.push(m);
        queueMicrotask(() => host.push({ jsonrpc: "2.0", id: m.id as number, error: { code: -32603, message: "cannot read project" } }));
        return;
      }
      return original(s, m);
    };
    await startSession("C:/p");
    expect(lspStore.get().phase).toBe("failed");
    expect(lspStore.get().message).toContain("cannot read project");
    expect(getClient()).toBeNull();
  });

  it("a newer start replaces an older one that is still starting", async () => {
    let release!: () => void;
    host.gate = new Promise<void>((r) => (release = r));
    const first = startSession("C:/one");
    await flush();
    host.gate = null;
    const second = startSession("C:/two");
    release();
    await Promise.all([first, second]);
    expect(host.startedRoots).toEqual(["C:/one", "C:/two"]);
    expect(lspStore.get().phase).toBe("running");
    const inits = host.sentMethods("initialize");
    expect(inits).toHaveLength(1);
    expect(inits[0]!.params).toMatchObject({ rootPath: "C:/two" });
  });
});

describe("messages and status from the host", () => {
  it("routes server notifications to the client and answers server requests", async () => {
    await startSession("C:/p");
    const client = getClient()!;
    const got: Array<[string, number]> = [];
    client.onDiagnostics((uri, d) => got.push([uri, d.length]));
    host.push({
      jsonrpc: "2.0",
      method: "textDocument/publishDiagnostics",
      params: { uri: "file:///c%3A/p/a.sv", diagnostics: [{ range: { start: { line: 0, character: 0 }, end: { line: 0, character: 1 } }, message: "x" }] },
    });
    expect(got).toEqual([["file:///c%3A/p/a.sv", 1]]);
    host.push({ jsonrpc: "2.0", id: "srv1", method: "workspace/configuration", params: { items: [{}, {}] } });
    host.push({ jsonrpc: "2.0", id: "srv2", method: "client/registerCapability", params: {} });
    await flush();
    const replies = host.sent.filter((m) => m.id === "srv1" || m.id === "srv2");
    expect(replies).toContainEqual({ jsonrpc: "2.0", id: "srv1", result: [null, null] });
    expect(replies).toContainEqual({ jsonrpc: "2.0", id: "srv2", result: null });
  });

  it("ignores messages of other sessions", async () => {
    await startSession("C:/p");
    const got: string[] = [];
    getClient()!.onDiagnostics((u) => got.push(u));
    host.push({ jsonrpc: "2.0", method: "textDocument/publishDiagnostics", params: { uri: "file:///x", diagnostics: [] } }, 99);
    expect(got).toEqual([]);
  });

  it("shows a crash restart and recovers without losing the client", async () => {
    await startSession("C:/p");
    const client = getClient()!;
    host.status("restarting", { restarts: 1 });
    expect(lspStore.get()).toMatchObject({ phase: "restarting", restarts: 1 });
    expect(getClient()).toBe(client);
    host.status("running", { restarts: 1 });
    expect(lspStore.get()).toMatchObject({ phase: "running", restarts: 1, message: null });
    expect(getClient()).toBe(client);
  });

  it("gives up when the host says failed: client gone, log kept, requests rejected", async () => {
    const seen: Array<LspClient | null> = [];
    await startSession("C:/p");
    const client = getClient()!;
    onClient((c) => seen.push(c));
    const pending = client.hover("file:///c%3A/p/a.sv", { line: 0, character: 0 }).catch((e: unknown) => e);
    host.handlers.set("textDocument/hover", () => new Promise(() => undefined));
    host.status("failed", { detail: "slang-server crashed 3 times", log: ["segfault"], restarts: 3 });
    expect(lspStore.get()).toMatchObject({ phase: "failed", message: "slang-server crashed 3 times", log: ["segfault"], restarts: 3 });
    expect(getClient()).toBeNull();
    expect(seen).toEqual([null]);
    await pending; // does not hang
    await restartSession();
    expect(lspStore.get().phase).toBe("running");
    expect(host.sessions).toBe(2);
  });

  it("applies a failure that arrived before start returned", async () => {
    // The host can emit a status before `lsp_start` has returned the session id.
    const start = host.start.bind(host);
    host.start = async (root) => {
      const info = await start(root);
      host.status("failed", { detail: "died at once" }, info.session);
      return info;
    };
    await startSession("C:/p");
    expect(lspStore.get()).toMatchObject({ phase: "failed", message: "died at once" });
  });
});

describe("stopping", () => {
  it("stops the host, drops the client and goes quiet", async () => {
    await startSession("C:/p");
    const seen: Array<LspClient | null> = [];
    onClient((c) => seen.push(c));
    await stopSession();
    expect(host.stops).toBeGreaterThan(0);
    expect(getClient()).toBeNull();
    expect(seen).toEqual([null]);
    expect(lspStore.get().phase).toBe("off");
  });
});

describe("client requests", () => {
  it("returns nothing for features the server does not offer", async () => {
    host.capabilities = { textDocumentSync: 1 };
    await startSession("C:/p");
    const c = getClient()!;
    expect(await c.hover("file:///a", { line: 0, character: 0 })).toBeNull();
    expect(await c.completion("file:///a", { line: 0, character: 0 })).toEqual([]);
    expect(await c.documentSymbols("file:///a")).toEqual([]);
    expect(host.sentMethods("textDocument/hover")).toHaveLength(0);
  });

  it("treats a restarting server (-32002) as an empty answer, but surfaces real errors", async () => {
    await startSession("C:/p");
    const c = getClient()!;
    host.handlers.set("textDocument/hover", () => {
      throw { code: -32002, message: "slang-server is restarting; try again" };
    });
    expect(await c.hover("file:///a", { line: 0, character: 0 })).toBeNull();
    host.handlers.set("textDocument/definition", () => {
      throw { code: -32603, message: "internal" };
    });
    await expect(c.definition("file:///a", { line: 0, character: 0 })).rejects.toMatchObject({ code: -32603 });
  });

  it("accepts both completion answer shapes and passes the trigger character", async () => {
    await startSession("C:/p");
    const c = getClient()!;
    host.handlers.set("textDocument/completion", () => ({ isIncomplete: true, items: [{ label: "count" }] }));
    const r = await c.completion("file:///a", { line: 1, character: 2 }, ".");
    expect(r.map((i) => i.label)).toEqual(["count"]);
    expect(r.incomplete).toBe(true);
    expect(host.sentMethods("textDocument/completion")[0]!.params).toMatchObject({ context: { triggerKind: 2, triggerCharacter: "." } });
    host.handlers.set("textDocument/completion", () => [{ label: "a" }, { label: "b" }]);
    expect(await c.completion("file:///a", { line: 0, character: 0 })).toHaveLength(2);
  });
});

describe("document sync", () => {
  it("opens once, sends incremental changes, closes", async () => {
    await startSession("C:/p");
    const c = getClient()!;
    c.didOpen("file:///a", "systemverilog", 1, "module m; endmodule");
    c.didOpen("file:///a", "systemverilog", 1, "again"); // ignored: already open
    c.didChange("file:///a", 2, [{ range: { start: { line: 0, character: 0 }, end: { line: 0, character: 0 } }, text: "x" }], () => "full");
    c.didClose("file:///a");
    c.didChange("file:///a", 3, [{ text: "ignored: not open" }], () => "full");
    const methods = host.sent.map((m) => m.method).filter((m) => m?.startsWith("textDocument/"));
    expect(methods).toEqual(["textDocument/didOpen", "textDocument/didChange", "textDocument/didClose"]);
    expect(host.sentMethods("textDocument/didChange")[0]!.params).toMatchObject({ textDocument: { uri: "file:///a", version: 2 }, contentChanges: [{ text: "x" }] });
  });

  it("sends the whole text to a server that only does full sync", async () => {
    host.capabilities = { textDocumentSync: 1 };
    await startSession("C:/p");
    const c = getClient()!;
    c.didOpen("file:///a", "verilog", 1, "a");
    c.didChange("file:///a", 2, [{ range: { start: { line: 0, character: 0 }, end: { line: 0, character: 0 } }, text: "b" }], () => "ab");
    expect(host.sentMethods("textDocument/didChange")[0]!.params).toMatchObject({ contentChanges: [{ text: "ab" }] });
  });
});
