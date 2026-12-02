// Cross-probing against a fake bridge and a fake Surfer host: no Tauri, no slang, no window. The JSON
// in fixtures/ is what the Rust commands really return for the 3-level design (see the `fixture_*`
// test in app/src-tauri/src/crossprobe.rs), so the parsers are tested on the real shapes.

import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { layoutStore } from "../../core/layout.ts";
import { tabsStore } from "../../core/tabs.ts";
import { projectStore } from "../project/api.ts";
import { runsStore } from "../runs/api.ts";
import { addIdentifierToWaveform, openWaveform, publishView, setSignalResolver, waveformsStore } from "../waveform/api.ts";
import { setWaveformBridge } from "../waveform/bridge.ts";
import type { WaveformBridge, WaveformFile } from "../waveform/bridge.ts";
import { createControl } from "../waveform/control.ts";
import type { FromHost, HostTransport, ToHost } from "../waveform/control.ts";
import { CLIENT_CAPABILITIES } from "../waveform/wcp.ts";
import connectionsEn from "./fixtures/connections_en.json";
import connectionsQ from "./fixtures/connections_q.json";
import findJson from "./fixtures/find.json";
import resolveJson from "./fixtures/resolve.json";
import statusJson from "./fixtures/status.json";
import { alignToWave, commonTail } from "./align.ts";
import { setCrossprobeBridge } from "./bridge.ts";
import type { CrossprobeBridge } from "./bridge.ts";
import { parseBuilt, parseConnections, parseFindResult, parseHits, parseStatus } from "./parse.ts";
import { indexStore, installAutoRebuild, ensureIndex, resetIndex, scheduleRebuild } from "./session.ts";
import { answerChoice, gotoDeclaration, traceIdentifier, traceStore } from "./trace.ts";
import { TracePanel } from "./TracePanel.tsx";
import type { Built, Connections, IndexStatus } from "./types.ts";
import { addPathsToWaveform, installWaveformEvents, resolveForWaveform } from "./waveform.ts";

const openFile = vi.hoisted(() => vi.fn(() => Promise.resolve()));
vi.mock("../editor/api.ts", () => ({ openFile }));

const ROOT = "C:/proj";

const status: IndexStatus = parseStatus(statusJson);
const find = parseFindResult(findJson);
const connQ = parseConnections(connectionsQ)!;
const connEn = parseConnections(connectionsEn)!;

function fakeBridge(over: Partial<CrossprobeBridge> = {}): CrossprobeBridge {
  const built = (): Built => ({ status, record: null });
  return {
    build: vi.fn(() => Promise.resolve(built())),
    cancel: vi.fn(() => Promise.resolve(true)),
    status: vi.fn(() => Promise.resolve(status)),
    find: vi.fn(() => Promise.resolve(find)),
    resolvePath: vi.fn(() => Promise.resolve(parseHits(resolveJson))),
    connections: vi.fn((a: { path: string }) => Promise.resolve<Connections | null>(a.path.endsWith(".en") ? connEn : connQ)),
    ...over,
  };
}

beforeEach(() => {
  projectStore.set({ info: { name: "h3", root: ROOT, top: "top", backends: [] }, tree: [], loading: false, error: null });
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
  waveformsStore.set({ views: {}, lastTabId: null, notice: null });
  runsStore.set({ current: null, lines: [], dropped: 0, latest: {}, last: null });
  layoutStore.set((s) => ({ ...s, bottomPanel: "output", bottomOpen: false }));
  traceStore.set({ choice: null, signal: null, connections: null, loading: false, error: null, focus: "drivers", history: [] });
  resetIndex();
  openFile.mockClear();
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  setSignalResolver(null);
});

describe("parsers on the Rust fixtures", () => {
  it("reads the index status", () => {
    expect(status).toMatchObject({ available: true, stale: false, tops: ["top"], instances: 4, newer_failure: null });
    expect(status.signals).toBeGreaterThan(10);
  });

  it("reads find results: one hit per instance, with the declaration", () => {
    expect(find.scoped).toBe(true);
    expect(find.hits.map((h) => h.path)).toEqual(["top.u_mid.u_a.q", "top.u_mid.u_b.q"]);
    expect(find.hits[0]).toMatchObject({ direction: "out", kind: "variable", decl: { file: "rtl/leaf.v", line: 4 } });
  });

  it("reads connections with source text, scope and the signals across ports", () => {
    expect(connQ.drivers).toHaveLength(1);
    expect(connQ.drivers[0]).toMatchObject({ kind: "nonblocking", scope: "always", text: "q <= next;", at: { line: 10 } });
    expect(connQ.drivers[0]!.related).toEqual(["top.u_mid.u_a.next"]);
    const port = connQ.loads.find((l) => l.kind === "port")!;
    expect(port.via).toBe("top.u_mid.a");
    expect(connEn.drivers[0]).toMatchObject({ kind: "port", at: { file: "rtl/mid.v", line: 9 } });
  });

  it("refuses a drifted shape with the path of the field", () => {
    expect(() => parseFindResult({ hits: [{ path: "x" }], scoped: true })).toThrow(/find\.hits\[0\]\.name/);
    expect(() => parseStatus({ ...statusJson, instances: "4" })).toThrow(/status\.instances/);
    expect(parseConnections(null)).toBeNull();
    expect(() => parseBuilt({ status: statusJson, record: { ok: true } })).toThrow(/summary/);
  });
});

describe("matching index paths to waveform names", () => {
  it("prefers the exact name", () => {
    expect(alignToWave("tb.dut.count", ["tb.count", "tb.dut.count"])).toEqual(["tb.dut.count"]);
  });

  it("matches by the longest common tail when the roots differ", () => {
    expect(commonTail("tb.dut.u_a.q", "mid.u_a.q")).toBe(2);
    expect(alignToWave("tb.dut.u_mid.u_a.q", ["counter.u_mid.u_a.q", "counter.u_mid.u_b.q"])).toEqual(["counter.u_mid.u_a.q"]);
  });

  it("accepts the leaf alone only for a lone candidate in a top scope", () => {
    expect(alignToWave("tb.dut.count", ["counter.count"])).toEqual(["counter.count"]);
    expect(alignToWave("counter.count", ["tb.dut.count"])).toEqual(["tb.dut.count"]);
    expect(alignToWave("tb.dut.count", ["a.count", "b.count"])).toEqual([]);
    // Same root, different instance: that is another signal, not a renamed top.
    expect(alignToWave("top.u_mid.u_a.q", ["top.other.q"])).toEqual([]);
    expect(alignToWave("tb.dut.count", [])).toEqual([]);
  });
});

describe("the index session", () => {
  it("builds on demand and reports ready", async () => {
    const bridge = fakeBridge();
    setCrossprobeBridge(bridge);
    const s = await ensureIndex();
    expect(s.phase).toBe("ready");
    expect(bridge.build).toHaveBeenCalledWith(expect.objectContaining({ root: ROOT, force: false }));
    expect(indexStore.get().status?.instances).toBe(4);
  });

  it("shares one build between callers that ask at the same time", async () => {
    const bridge = fakeBridge();
    setCrossprobeBridge(bridge);
    await Promise.all([ensureIndex(), ensureIndex(), ensureIndex()]);
    expect(bridge.build).toHaveBeenCalledTimes(1);
  });

  it("says the design has errors when there is no index to fall back on", async () => {
    setCrossprobeBridge(
      fakeBridge({
        build: vi.fn(() =>
          Promise.resolve<Built>({
            status: { ...status, available: false, instances: 0, signals: 0, tops: [] },
            record: { ok: false, summary: "slang failed (1 error(s))", diagnostics: [{ severity: "error", message: "unknown module 'nope'" }] },
          }),
        ),
      }),
    );
    const s = await ensureIndex();
    expect(s).toMatchObject({ phase: "failed", message: "unknown module 'nope'" });
  });

  it("keeps the last good index when the newest build failed, and says so", async () => {
    setCrossprobeBridge(fakeBridge({ build: vi.fn(() => Promise.resolve<Built>({ status: { ...status, newer_failure: "design has 1 error(s)" }, record: null })) }));
    const s = await ensureIndex();
    expect(s.phase).toBe("ready");
    expect(s.message).toMatch(/last good elaboration/);
  });

  it("stops background rebuilds when slang cannot run, until a manual retry", async () => {
    vi.useFakeTimers();
    const build = vi.fn(() => Promise.reject(new Error("slang not found (looked in: native). Run `indie doctor` for details.")));
    setCrossprobeBridge(fakeBridge({ build }));
    const s = await ensureIndex();
    expect(s).toMatchObject({ phase: "unavailable" });
    expect(s.message).toMatch(/slang not found/);
    scheduleRebuild(10);
    await vi.advanceTimersByTimeAsync(50);
    expect(build).toHaveBeenCalledTimes(1);
    await ensureIndex();
    expect(build).toHaveBeenCalledTimes(1);
    build.mockImplementationOnce(() => Promise.resolve({ status, record: null }) as never);
    expect((await ensureIndex({ force: true })).phase).toBe("ready");
  });

  it("rebuilds once, soon, after a burst of saves of Verilog files only", async () => {
    vi.useFakeTimers();
    const bridge = fakeBridge();
    setCrossprobeBridge(bridge);
    const off = installAutoRebuild();
    await vi.advanceTimersByTimeAsync(400); // the initial build at project open
    expect(bridge.build).toHaveBeenCalledTimes(1);

    const file = (id: string, path: string) => ({ id, kind: "file", title: id, params: { path } });
    act(() => tabsStore.set({ tabs: [file("file:a", "C:/proj/rtl/a.v"), file("file:n", "C:/proj/README.md")], activeId: "file:a", dirty: { "file:a": true, "file:n": true } }));
    act(() => tabsStore.set((s) => ({ ...s, dirty: { "file:n": true } }))); // a.v saved
    act(() => tabsStore.set((s) => ({ ...s, dirty: { "file:a": true } })));
    act(() => tabsStore.set((s) => ({ ...s, dirty: {} }))); // a.v saved again, README saved
    await vi.advanceTimersByTimeAsync(900);
    expect(bridge.build).toHaveBeenCalledTimes(2);

    // Saving a non-HDL file alone does nothing.
    act(() => tabsStore.set((s) => ({ ...s, dirty: { "file:n": true } })));
    act(() => tabsStore.set((s) => ({ ...s, dirty: {} })));
    await vi.advanceTimersByTimeAsync(900);
    expect(bridge.build).toHaveBeenCalledTimes(2);
    off();
  });
});

// ---- a fake Surfer, as in the waveform tests ----------------------------------------------

class FakeSurfer implements HostTransport {
  sent: ToHost[] = [];
  private listener: ((m: FromHost) => void) | null = null;
  greeting: string[] = [];
  post(m: ToHost): void {
    this.sent.push(m);
    queueMicrotask(() => {
      if (m.kind === "hello") this.listener?.({ kind: "ready" });
      else if (m.kind === "load") this.wcp({ type: "event", event: "waveforms_loaded", source: m.url });
      else if (m.kind === "wcp" && m.payload.type === "greeting") {
        this.greeting = m.payload.commands;
        this.wcp({ type: "greeting", version: "0", commands: [] });
      } else if (m.kind === "wcp" && m.payload.type === "command") {
        this.wcp(m.payload.command === "add_items" ? { type: "response", command: "add_items", ids: m.payload.items.map((_, i) => i + 1) } : { type: "response", command: "ack" });
      }
    });
  }
  subscribe(l: (m: FromHost) => void): () => void {
    this.listener = l;
    return () => {
      this.listener = null;
    };
  }
  wcp(payload: unknown): void {
    this.listener?.({ kind: "wcp", payload });
  }
  added(): string[] {
    return this.sent.flatMap((m) => (m.kind === "wcp" && m.payload.type === "command" && m.payload.command === "add_items" ? m.payload.items : []));
  }
}

const waveFile: WaveformFile = { token: "w1", name: "waves.vcd", rel: "runs/sim/1/waves.vcd", size: 10, format: "vcd", timescale: "1ps" };

async function withViewer(waveNames: string[]) {
  const host = new FakeSurfer();
  const bridge: WaveformBridge = {
    open: vi.fn(() => Promise.resolve(waveFile)),
    // The real one lists the signals whose last component is the name.
    findSignals: vi.fn((_f: WaveformFile, name: string) => Promise.resolve(waveNames.filter((n) => n.split(".").at(-1) === name))),
    topSignals: () => Promise.resolve([]),
    urlFor: () => "http://indiewave.localhost/w1%2Fwaves.vcd",
    viewerAvailable: () => Promise.resolve(true),
  };
  setWaveformBridge(bridge);
  const tabId = openWaveform("runs/sim/1/waves.vcd");
  const control = createControl(host);
  publishView({ tabId, file: waveFile, control, loaded: control.load("u://w") });
  await control.ready;
  return { host, tabId, control };
}

describe("editor -> waveform", () => {
  const instances = ["top.clk", "top.u_mid.u_a.q", "top.u_mid.u_b.q", "top.u_mid.u_a.clk"];

  it("adds the instance the index names, not a guess", async () => {
    const bridge = fakeBridge({ find: vi.fn(() => Promise.resolve({ hits: [find.hits[1]!], scoped: true })) });
    setCrossprobeBridge(bridge);
    setSignalResolver(resolveForWaveform);
    const { host } = await withViewer(instances);
    const r = await addIdentifierToWaveform("q", { file: "C:/proj/rtl/leaf.v", line: 10 });
    expect(r.ok).toBe(true);
    expect(host.added()).toEqual(["top.u_mid.u_b.q"]);
    // The cursor's file is sent project-relative.
    expect(bridge.find).toHaveBeenCalledWith({ root: ROOT, name: "q", file: "rtl/leaf.v", line: 10 });
  });

  it("asks which instance when the module is instantiated twice, and adds the chosen ones", async () => {
    setCrossprobeBridge(fakeBridge());
    setSignalResolver(resolveForWaveform);
    const { host } = await withViewer(instances);
    const pending = addIdentifierToWaveform("q", { file: "C:/proj/rtl/leaf.v", line: 10 });
    await waitFor(() => expect(traceStore.get().choice).not.toBeNull());
    expect(traceStore.get().choice?.hits.map((h) => h.path)).toEqual(["top.u_mid.u_a.q", "top.u_mid.u_b.q"]);
    expect(layoutStore.get()).toMatchObject({ bottomPanel: "crossprobe", bottomOpen: true });
    act(() => answerChoice([traceStore.get().choice!.hits[1]!]));
    const r = await pending;
    expect(r.ok).toBe(true);
    expect(host.added()).toEqual(["top.u_mid.u_b.q"]);
  });

  it("does not add anything when the choice is dismissed", async () => {
    setCrossprobeBridge(fakeBridge());
    setSignalResolver(resolveForWaveform);
    const { host } = await withViewer(instances);
    const pending = addIdentifierToWaveform("q", { file: "C:/proj/rtl/leaf.v", line: 10 });
    await waitFor(() => expect(traceStore.get().choice).not.toBeNull());
    act(() => answerChoice([]));
    const r = await pending;
    expect(r).toMatchObject({ ok: false, message: "No instance chosen." });
    expect(host.added()).toEqual([]);
  });

  it("explains an instance that was not dumped, and falls back to the guess when the name is not a signal", async () => {
    setCrossprobeBridge(fakeBridge());
    setSignalResolver(resolveForWaveform);
    await withViewer(["top.other.q"]);
    const gone = await addIdentifierToWaveform("q", { file: "C:/proj/rtl/leaf.v", line: 10 });
    expect(gone.ok).toBe(false);
    expect(gone.message).toMatch(/not in this waveform/);

    cleanup();
    setCrossprobeBridge(fakeBridge({ find: vi.fn(() => Promise.resolve({ hits: [], scoped: false })) }));
    const { host } = await withViewer(["tb.q", "tb.dut.q"]);
    const guessed = await addIdentifierToWaveform("q");
    expect(guessed.ok).toBe(true);
    expect(host.added()).toEqual(["tb.dut.q"]); // 3D's dut/uut ranking, as before
  });

  it("falls back to the guess when the index cannot be had", async () => {
    setCrossprobeBridge(fakeBridge({ build: vi.fn(() => Promise.reject(new Error("slang not found"))) }));
    setSignalResolver(resolveForWaveform);
    const { host } = await withViewer(["tb.q", "tb.dut.q"]);
    const r = await addIdentifierToWaveform("q");
    expect(r.ok).toBe(true);
    expect(host.added()).toEqual(["tb.dut.q"]);
  });

  it("adds a signal from the Trace panel by its index path, through the waveform's own names", async () => {
    const { host } = await withViewer(["counter.u_mid.u_a.q"]);
    const r = await addPathsToWaveform(["tb.dut.u_mid.u_a.q"]);
    expect(r.added).toEqual(["counter.u_mid.u_a.q"]);
    expect(host.added()).toEqual(["counter.u_mid.u_a.q"]);
    const nothing = await addPathsToWaveform(["top.nope"]);
    expect(nothing.ok).toBe(false);
  });
});

describe("waveform -> editor (Surfer's signal context menu)", () => {
  it("announces the capabilities that put the entries in Surfer's menu", async () => {
    const off = installWaveformEvents();
    expect(CLIENT_CAPABILITIES).toEqual(expect.arrayContaining(["waveforms_loaded", "goto_declaration", "add_drivers", "add_loads"]));
    const { host } = await withViewer([]);
    await vi.waitFor(() => expect(host.greeting).toEqual(expect.arrayContaining(["goto_declaration", "add_drivers", "add_loads"])));
    off();
  });

  it("opens the declaration when Surfer says go to declaration", async () => {
    setCrossprobeBridge(fakeBridge({ resolvePath: vi.fn(() => Promise.resolve([find.hits[0]!])) }));
    const off = installWaveformEvents();
    const { host, tabId } = await withViewer(["top.u_mid.u_a.q"]);
    host.wcp({ type: "event", event: "goto_declaration", variable: "top.u_mid.u_a.q" });
    await waitFor(() => expect(openFile).toHaveBeenCalledWith("rtl/leaf.v", { line: 4, column: 25 }));
    await waitFor(() => expect(waveformsStore.get().notice).toMatchObject({ tabId, error: false }));
    off();
  });

  it("says so in the viewer when the signal is not in the design", async () => {
    setCrossprobeBridge(fakeBridge({ resolvePath: vi.fn(() => Promise.resolve([])) }));
    const off = installWaveformEvents();
    const { host } = await withViewer(["tb.x"]);
    host.wcp({ type: "event", event: "goto_declaration", variable: "tb.x" });
    await waitFor(() => expect(waveformsStore.get().notice).toMatchObject({ error: true, text: expect.stringMatching(/not in the elaborated design/) as unknown as string }));
    expect(openFile).not.toHaveBeenCalled();
    off();
  });

  it("lets the user pick when a waveform name matches several declarations", async () => {
    setCrossprobeBridge(fakeBridge({ resolvePath: vi.fn(() => Promise.resolve(find.hits)) }));
    const pending = gotoDeclaration("x.q");
    await waitFor(() => expect(traceStore.get().choice?.purpose).toBe("declaration"));
    act(() => answerChoice([find.hits[1]!]));
    expect((await pending).ok).toBe(true);
    expect(openFile).toHaveBeenCalledWith("rtl/leaf.v", { line: 4, column: 25 });
  });

  it("adds the signals that drive the one Surfer names", async () => {
    setCrossprobeBridge(fakeBridge({ resolvePath: vi.fn(() => Promise.resolve([find.hits[0]!])) }));
    const off = installWaveformEvents();
    const { host } = await withViewer(["top.u_mid.u_a.q", "top.u_mid.u_a.next"]);
    host.wcp({ type: "event", event: "add_drivers", variable: "top.u_mid.u_a.q" });
    await waitFor(() => expect(host.added()).toEqual(["top.u_mid.u_a.next"]));
    off();
  });

  it("adds the signals a signal feeds for add_loads", async () => {
    setCrossprobeBridge(fakeBridge({ resolvePath: vi.fn(() => Promise.resolve([find.hits[0]!])) }));
    const off = installWaveformEvents();
    const { host } = await withViewer(["top.u_mid.u_a.q", "top.u_mid.u_a.next", "top.u_mid.a"]);
    host.wcp({ type: "event", event: "add_loads", variable: "top.u_mid.u_a.q" });
    await waitFor(() => expect(host.added().sort()).toEqual(["top.u_mid.a", "top.u_mid.u_a.next"]));
    off();
  });
});

describe("the Trace panel", () => {
  it("shows drivers and loads for the identifier under the cursor and jumps to them", async () => {
    setCrossprobeBridge(fakeBridge({ find: vi.fn(() => Promise.resolve({ hits: [find.hits[0]!], scoped: true })) }));
    render(<TracePanel />);
    await act(async () => {
      await traceIdentifier({ name: "q", file: "C:/proj/rtl/leaf.v", line: 10 }, "drivers");
    });
    expect(await screen.findByText("top.u_mid.u_a.q")).toBeTruthy();
    expect(screen.getByText("q <= next;")).toBeTruthy();
    expect(screen.getByText(/nonblocking <= in always/)).toBeTruthy();
    expect(layoutStore.get()).toMatchObject({ bottomPanel: "crossprobe", bottomOpen: true });

    fireEvent.click(screen.getByText("rtl/leaf.v:10"));
    expect(openFile).toHaveBeenCalledWith("rtl/leaf.v", { line: 10, column: expect.any(Number) as unknown as number });

    // Loads tab: the port connection in mid.v, with the signal on the other side as a chip.
    fireEvent.click(screen.getByRole("tab", { name: /Loads/ }));
    expect(await screen.findByText("rtl/mid.v:8")).toBeTruthy();
    expect(screen.getByText("assign next = q + 1'b1;")).toBeTruthy();
    expect(screen.getByText("via top.u_mid.a")).toBeTruthy();
  });

  it("follows a signal from a link and goes back", async () => {
    const connections = vi.fn((a: { path: string }) => Promise.resolve<Connections | null>(a.path === "top.u_mid.u_b.en" ? connEn : connQ));
    setCrossprobeBridge(fakeBridge({ connections }));
    render(<TracePanel />);
    // `find` answers two instances: the chooser comes up (the call waits for the answer) and the
    // first one is picked.
    void traceIdentifier({ name: "q" }, "loads");
    expect(await screen.findByText(/is in 2 instances/)).toBeTruthy();
    fireEvent.click(screen.getByText("top.u_mid.u_a.q", { selector: "button" }));
    await screen.findByText("rtl/mid.v:8");

    fireEvent.click(screen.getByText("via top.u_mid.a"));
    await waitFor(() => expect(connections).toHaveBeenLastCalledWith({ root: ROOT, path: "top.u_mid.a" }));
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    await waitFor(() => expect(connections).toHaveBeenLastCalledWith({ root: ROOT, path: "top.u_mid.u_a.q" }));
  });

  it("says what is wrong when the identifier is not a signal or the index is unavailable", async () => {
    setCrossprobeBridge(fakeBridge({ find: vi.fn(() => Promise.resolve({ hits: [], scoped: false })) }));
    render(<TracePanel />);
    await act(async () => {
      await traceIdentifier({ name: "WIDTH_X" }, "drivers");
    });
    expect((await screen.findByRole("alert")).textContent).toMatch(/not a signal in the elaborated design/);

    resetIndex();
    setCrossprobeBridge(fakeBridge({ build: vi.fn(() => Promise.reject(new Error("slang not found")) ) }));
    await act(async () => {
      await traceIdentifier({ name: "q" }, "drivers");
    });
    expect((await screen.findByRole("alert")).textContent).toMatch(/slang not found/);
    expect(screen.getByText(/Unavailable: slang not found/)).toBeTruthy();
  });

  it("starts with an empty state (its action needs a project) and a status line in words", () => {
    render(<TracePanel />);
    expect(screen.getByText("No signal traced yet")).toBeTruthy();
    expect(screen.getByText(/Not elaborated yet/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Back" })?.hasAttribute("disabled")).toBe(true);
  });

  it("adds the traced signal to the waveform", async () => {
    setCrossprobeBridge(fakeBridge({ find: vi.fn(() => Promise.resolve({ hits: [find.hits[0]!], scoped: true })) }));
    const { host } = await withViewer(["top.u_mid.u_a.q"]);
    render(<TracePanel />);
    await act(async () => {
      await traceIdentifier({ name: "q", file: "C:/proj/rtl/leaf.v", line: 10 }, "drivers");
    });
    fireEvent.click(await screen.findByRole("button", { name: "Add to waveform" }));
    await waitFor(() => expect(host.added()).toEqual(["top.u_mid.u_a.q"]));
  });
});
