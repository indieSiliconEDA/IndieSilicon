// The waveform feature against a mocked iframe: no Surfer, no Tauri. A fake host plays the part of
// public/surfer/index.html and Surfer's WCP server, using the message shapes recorded in wcp.ts.

import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { layoutStore, maximisedStore } from "../../core/layout.ts";
import { tabsStore } from "../../core/tabs.ts";
import type { RunRecord } from "../../ipc/index.ts";
import { projectStore } from "../project/api.ts";
import { runsStore } from "../runs/api.ts";
import {
  addIdentifierToWaveform,
  identifierAt,
  openWaveform,
  publishView,
  rankSignals,
  waveformActionFor,
  waveformArtifacts,
  waveformsStore,
} from "./api.ts";
import { setWaveformBridge } from "./bridge.ts";
import type { WaveformBridge, WaveformFile } from "./bridge.ts";
import { HOST_NS, createControl, iframeTransport } from "./control.ts";
import type { FromHost, HostTransport, ToHost } from "./control.ts";
import { formatTicks, parseTimeToTicks, tickFemtoseconds } from "./time.ts";
import { WaveformTab } from "./WaveformTab.tsx";
import { WcpError, WcpSession, toTimestamp } from "./wcp.ts";

const ROOT = "C:/proj";

/** A host page and a Surfer that answer like the real ones. */
class FakeHost implements HostTransport {
  sent: ToHost[] = [];
  private listener: ((m: FromHost) => void) | null = null;
  /** Names the fake Surfer knows; others make `add_items` return no ids. */
  known = new Set(["tb.dut.count", "tb.clk"]);
  nextId = 1;
  autoReady = true;
  autoLoaded = true;
  fail: string | null = null;

  post(m: ToHost): void {
    this.sent.push(m);
    queueMicrotask(() => this.handle(m));
  }
  subscribe(l: (m: FromHost) => void): () => void {
    this.listener = l;
    return () => {
      this.listener = null;
    };
  }
  emit(m: FromHost): void {
    this.listener?.(m);
  }
  private wcp(payload: unknown): void {
    this.emit({ kind: "wcp", payload });
  }
  private handle(m: ToHost): void {
    if (m.kind === "hello") {
      if (this.autoReady) this.emit({ kind: "ready" });
    } else if (m.kind === "load") {
      if (this.autoLoaded) this.wcp({ type: "event", event: "waveforms_loaded", source: m.url });
    } else if (m.kind === "wcp") {
      const p = m.payload;
      if (p.type === "greeting") return this.wcp({ type: "greeting", version: "0", commands: ["add_items"] });
      if (this.fail) return this.wcp({ type: "error", error: p.command, arguments: [], message: this.fail });
      if (p.command === "add_items") {
        const ids = p.items.filter((n) => this.known.has(n)).map(() => this.nextId++);
        return this.wcp({ type: "response", command: "add_items", ids });
      }
      this.wcp({ type: "response", command: "ack" });
    }
  }
  commands(): string[] {
    return this.sent.filter((m) => m.kind === "wcp").map((m) => (m.payload.type === "command" ? m.payload.command : m.payload.type));
  }
}

const flush = () => act(async () => void (await new Promise((r) => setTimeout(r, 0))));

beforeEach(() => {
  projectStore.set({ info: { name: "counter", root: ROOT, top: "counter", backends: [] }, tree: [], loading: false, error: null });
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
  waveformsStore.set({ views: {}, lastTabId: null, notice: null });
  runsStore.set({ current: null, lines: [], dropped: 0, latest: {}, last: null });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("WcpSession", () => {
  it("greets, answers requests in order, and turns errors into WcpError", async () => {
    const sent: unknown[] = [];
    const s = new WcpSession((m) => sent.push(m));
    const g = s.greet();
    expect(sent[0]).toEqual({ type: "greeting", version: "0", commands: ["waveforms_loaded"] });
    s.receive({ type: "greeting", version: "0", commands: [] });
    await g;

    const a = s.request({ command: "set_cursor", timestamp: 5 });
    const b = s.request({ command: "add_items", items: ["x"], recursive: false });
    expect(sent[1]).toEqual({ type: "command", command: "set_cursor", timestamp: 5 });
    s.receive({ type: "response", command: "ack" });
    s.receive({ type: "error", error: "add_items", arguments: [], message: "No waveform loaded" });
    await expect(a).resolves.toMatchObject({ command: "ack" });
    await expect(b).rejects.toBeInstanceOf(WcpError);
    await expect(b).rejects.toThrow("No waveform loaded");
  });

  it("times out a request, drops its late answer, and keeps later answers matched", async () => {
    vi.useFakeTimers();
    const s = new WcpSession(() => undefined, 1000);
    const slow = s.request({ command: "clear" });
    const slowResult = slow.catch((e: Error) => e.message);
    await vi.advanceTimersByTimeAsync(1001);
    expect(await slowResult).toContain('did not answer "clear"');
    const next = s.request({ command: "reload" });
    s.receive({ type: "response", command: "ack" }); // the late answer to "clear"
    s.receive({ type: "response", command: "add_items", ids: [9] }); // the answer to "reload"
    await expect(next).resolves.toMatchObject({ ids: [9] });
  });

  it("ignores unknown shapes and rejects everything on close", async () => {
    const s = new WcpSession(() => undefined);
    s.receive(null);
    s.receive({ type: "mystery" });
    const p = s.request({ command: "clear" });
    s.close(new Error("gone"));
    await expect(p).rejects.toThrow("gone");
    await expect(s.request({ command: "clear" })).rejects.toThrow("gone");
  });

  it("only accepts whole, non-negative, safe timestamps", () => {
    expect(toTimestamp(12n)).toBe(12);
    expect(() => toTimestamp(-1)).toThrow(RangeError);
    expect(() => toTimestamp(1.5)).toThrow(RangeError);
    expect(() => toTimestamp(2n ** 60n)).toThrow(RangeError);
  });
});

describe("WaveformControl over a mocked host", () => {
  it("greets after the host is ready, loads, and drives the viewer", async () => {
    const host = new FakeHost();
    const control = createControl(host);
    await control.ready;
    await control.load("http://indiewave.localhost/w1%2Fwaves.vcd");
    expect(host.sent.find((m) => m.kind === "load")).toEqual({ kind: "load", url: "http://indiewave.localhost/w1%2Fwaves.vcd", keep: "Clear" });

    expect(await control.addSignals(["tb.dut.count", "tb.nope"])).toEqual([1]);
    await control.setCursor(200n);
    await control.zoomTo(0, 400);
    await control.scrollTo(100);
    await control.zoomToFit();
    await control.clear();
    expect(host.commands()).toEqual(["greeting", "add_items", "set_cursor", "set_viewport_range", "set_viewport_to", "zoom_to_fit", "clear"]);

    const cursor = host.sent.find((m) => m.kind === "wcp" && m.payload.type === "command" && m.payload.command === "set_cursor");
    expect(cursor).toMatchObject({ payload: { type: "command", command: "set_cursor", timestamp: 200 } });
    control.dispose();
  });

  it("reload loads the same URL again and keeps the signals", async () => {
    const host = new FakeHost();
    const control = createControl(host);
    await control.load("u://a");
    await control.reload();
    const loads = host.sent.filter((m) => m.kind === "load");
    expect(loads).toEqual([
      { kind: "load", url: "u://a", keep: "Clear" },
      { kind: "load", url: "u://a", keep: "KeepAll" },
    ]);
    await expect(createControl(new FakeHost()).reload()).rejects.toThrow();
  });

  it("surfaces server errors, bad arguments, and a viewer that never starts", async () => {
    const host = new FakeHost();
    const control = createControl(host);
    await control.ready;
    host.fail = "No waveform loaded";
    await expect(control.addSignals(["tb.clk"])).rejects.toThrow("No waveform loaded");
    await expect(control.zoomTo(10, 10)).rejects.toThrow(RangeError);
    await expect(control.setCursor(-5)).rejects.toThrow(RangeError);

    vi.useFakeTimers();
    const dead = new FakeHost();
    dead.autoReady = false;
    const c2 = createControl(dead, { readyTimeoutMs: 500 });
    const failed = c2.ready.catch((e: Error) => e.message);
    await vi.advanceTimersByTimeAsync(501);
    expect(await failed).toBe("The waveform viewer did not start");
  });

  it("fails a load when the host reports an error or the file never finishes", async () => {
    const host = new FakeHost();
    host.autoLoaded = false;
    const control = createControl(host, { loadTimeoutMs: 300 });
    await control.ready;
    const p = control.load("u://x");
    const caught = p.catch((e: Error) => e.message);
    await flush();
    host.emit({ kind: "error", message: "Failed to fetch" });
    expect(await caught).toBe("Failed to fetch");

    vi.useFakeTimers();
    const host2 = new FakeHost();
    host2.autoLoaded = false;
    const c2 = createControl(host2, { loadTimeoutMs: 300 });
    await vi.advanceTimersByTimeAsync(1);
    const slow = c2.load("u://y").catch((e: Error) => e.message);
    await vi.advanceTimersByTimeAsync(301);
    expect(await slow).toContain("did not finish loading");
  });

  it("dispose rejects what is outstanding and ignores later messages", async () => {
    const host = new FakeHost();
    host.autoLoaded = false;
    const control = createControl(host);
    await control.ready;
    const p = control.load("u://z").catch((e: Error) => e.message);
    await flush();
    control.dispose();
    expect(await p).toBe("the waveform viewer was closed");
    host.emit({ kind: "ready" });
  });
});

describe("iframeTransport", () => {
  it("posts into the iframe and accepts messages only from it, in our namespace", () => {
    const postMessage = vi.fn();
    const frame = { contentWindow: { postMessage } } as unknown as HTMLIFrameElement;
    const t = iframeTransport(frame);
    const seen: FromHost[] = [];
    const off = t.subscribe((m) => seen.push(m));

    t.post({ kind: "hello" });
    expect(postMessage).toHaveBeenCalledWith({ ns: HOST_NS, kind: "hello" }, "*");

    const fire = (data: unknown, source: unknown) => window.dispatchEvent(new MessageEvent("message", { data, source: source as Window }));
    fire({ ns: HOST_NS, kind: "ready" }, frame.contentWindow);
    fire({ ns: HOST_NS, kind: "ready" }, window); // another window
    fire({ ns: "other", kind: "ready" }, frame.contentWindow); // another protocol
    fire("text", frame.contentWindow);
    expect(seen).toHaveLength(1);
    off();
    fire({ ns: HOST_NS, kind: "ready" }, frame.contentWindow);
    expect(seen).toHaveLength(1);
  });
});

describe("times", () => {
  it("converts text to ticks of the file's timescale", () => {
    expect(parseTimeToTicks("200ns", "1ps")).toBe(200_000n);
    expect(parseTimeToTicks("1.5 us", "1ns")).toBe(1500n);
    expect(parseTimeToTicks("40", "1ps")).toBe(40n);
    expect(parseTimeToTicks("5ns", undefined)).toBe(5n);
    expect(parseTimeToTicks("100ns", "10ns")).toBe(10n);
    expect(() => parseTimeToTicks("1500ps", "1ns")).toThrow("whole number of ticks");
    expect(() => parseTimeToTicks("soon", "1ns")).toThrow("not a time");
    expect(() => parseTimeToTicks("2.5", "1ns")).toThrow("whole number");
    expect(tickFemtoseconds("10 ps")).toBe(10_000n);
    expect(() => tickFemtoseconds("fast")).toThrow();
  });
  it("formats ticks for people", () => {
    expect(formatTicks(1200n, "1ps")).toBe("1200ps");
    expect(formatTicks(2000n, "1ps")).toBe("2ns");
    expect(formatTicks(0n, "1ps")).toBe("0");
  });
});

function record(over: Partial<RunRecord>): RunRecord {
  return {
    op: "sim",
    ok: true,
    summary: "PASS",
    run_dir: `${ROOT}/runs/sim/1`,
    started: "2026-11-26T10:00:00+00:00",
    duration_ms: 1,
    commands: [],
    diagnostics: [],
    metrics: {},
    artifacts: [],
    ...over,
  };
}

describe("entry points", () => {
  it("offers Open waveform for sim and test runs that left a VCD or FST", () => {
    const sim = record({ artifacts: [`${ROOT}/runs/sim/1/log.txt`, `${ROOT}/runs/sim/1/waves.vcd`] });
    expect(waveformActionFor(sim)).toEqual({ label: "Open waveform", path: `${ROOT}/runs/sim/1/waves.vcd` });
    expect(waveformActionFor(record({ artifacts: [`${ROOT}/runs/sim/1/log.txt`] }))).toBeNull();
    expect(waveformActionFor(null)).toBeNull();

    const test = record({ op: "test", ok: false, artifacts: [`${ROOT}/runs/test/1/results.xml`, `${ROOT}/runs/test/1/a.vcd`, `${ROOT}/runs/test/1/waves.fst`] });
    expect(waveformArtifacts(test)).toEqual([`${ROOT}/runs/test/1/waves.fst`, `${ROOT}/runs/test/1/a.vcd`]);
    expect(waveformActionFor(test)?.label).toBe("Open waveform");
  });

  it("offers Open counterexample for a failed formal run, using the failing task's trace", () => {
    const dir = `${ROOT}/runs/formal/1`;
    const formal = record({
      op: "formal",
      ok: false,
      run_dir: dir,
      artifacts: [`${dir}/formal_cover/engine_0/trace0.vcd`, `${dir}/formal_bmc/engine_0/trace.vcd`],
      metrics: {
        tasks: [
          { task: "cover", verdict: "pass", traces: ["formal_cover/engine_0/trace0.vcd"] },
          { task: "bmc", verdict: "fail", traces: ["formal_bmc/engine_0/trace.vcd"] },
        ],
      },
    });
    expect(waveformActionFor(formal)).toEqual({ label: "Open counterexample", path: `${dir}/formal_bmc/engine_0/trace.vcd` });
    // A passing formal run with only cover traces is not a counterexample.
    const passing = record({ ...formal, ok: true });
    expect(waveformActionFor(passing)?.label).toBe("Open trace");
  });

  it("openWaveform opens one tab per file and focuses it again", () => {
    const a = openWaveform("runs/sim/1/waves.vcd");
    const b = openWaveform(`${ROOT}/runs/sim/1/waves.vcd`);
    expect(a).toBe(b);
    const { tabs, activeId } = tabsStore.get();
    expect(tabs).toHaveLength(1);
    expect(tabs[0]).toMatchObject({ kind: "waveform", title: "waves.vcd", params: { path: `${ROOT}/runs/sim/1/waves.vcd` } });
    expect(activeId).toBe(a);
  });
});

describe("Add to waveform", () => {
  it("finds the identifier at the cursor", () => {
    const line = "  assign next = count + 1'b1;";
    expect(identifierAt(line, line.indexOf("count") + 3)).toBe("count");
    expect(identifierAt(line, line.indexOf("count") + 6)).toBe("count"); // just after the word
    expect(identifierAt(line, line.indexOf("count") + 1)).toBe("count"); // before its first letter
    expect(identifierAt(line, line.indexOf("1'b1") + 1)).toBeNull(); // a number
    expect(identifierAt("  ;  ", 3)).toBeNull();
    expect(identifierAt("", 1)).toBeNull();
  });

  it("prefers signals inside the dut and caps how many it adds", () => {
    expect(rankSignals(["tb.count"])).toEqual(["tb.count"]);
    expect(rankSignals(["tb.count", "tb.dut.count"])).toEqual(["tb.dut.count"]);
    expect(rankSignals(["tb.u_dut.count", "tb.dut2.count", "tb.x.count"])).toEqual(["tb.u_dut.count", "tb.dut2.count"]);
    const many = ["a.count", "b.count", "c.count", "d.count", "e.count", "f.count"];
    expect(rankSignals(many)).toHaveLength(4);
  });

  function fileFor(name = "waves.vcd"): WaveformFile {
    return { token: "w1", name, rel: `runs/sim/1/${name}`, size: 10, format: "vcd", timescale: "1ps" };
  }

  async function withViewer(found: string[]) {
    const host = new FakeHost();
    const bridge: WaveformBridge = {
      open: vi.fn(() => Promise.resolve(fileFor())),
      findSignals: vi.fn(() => Promise.resolve(found)),
      topSignals: vi.fn(() => Promise.resolve([])),
      urlFor: () => "http://indiewave.localhost/w1%2Fwaves.vcd",
      viewerAvailable: () => Promise.resolve(true),
    };
    setWaveformBridge(bridge);
    const tabId = openWaveform("runs/sim/1/waves.vcd");
    const control = createControl(host);
    publishView({ tabId, file: fileFor(), control, loaded: control.load("u://w") });
    return { host, bridge, tabId, control };
  }

  it("adds the chosen hierarchical name to the open viewer and reports it", async () => {
    const { host, bridge, tabId } = await withViewer(["tb.count", "tb.dut.count"]);
    const result = await addIdentifierToWaveform("count");
    expect(bridge.findSignals).toHaveBeenCalledWith(expect.objectContaining({ token: "w1" }), "count");
    expect(result).toEqual({ ok: true, message: "Added tb.dut.count. Also named count, not added: tb.count", added: ["tb.dut.count"] });
    expect(host.sent.find((m) => m.kind === "wcp" && m.payload.type === "command" && m.payload.command === "add_items")).toMatchObject({
      payload: { items: ["tb.dut.count"] },
    });
    expect(waveformsStore.get().notice).toEqual({ tabId, text: "Added tb.dut.count. Also named count, not added: tb.count", error: false });
    expect(tabsStore.get().activeId).toBe(tabId);
  });

  it("says so when the name is not in the file, and when there is no waveform at all", async () => {
    await withViewer([]);
    const none = await addIdentifierToWaveform("nope");
    expect(none).toMatchObject({ ok: false, message: 'No signal called "nope" in waves.vcd.' });
    expect(waveformsStore.get().notice?.error).toBe(true);

    tabsStore.set({ tabs: [], activeId: null, dirty: {} });
    waveformsStore.set({ views: {}, lastTabId: null, notice: null });
    const nothing = await addIdentifierToWaveform("count");
    expect(nothing.ok).toBe(false);
    expect(nothing.message).toContain("Run Sim first");
  });
});

describe("WaveformTab", () => {
  function bridgeFor(over: Partial<WaveformBridge> = {}): WaveformBridge {
    return {
      open: vi.fn(() => Promise.resolve({ token: "w1", name: "waves.vcd", rel: "runs/sim/1/waves.vcd", size: 10, format: "vcd" as const, timescale: "1ps" })),
      findSignals: vi.fn(() => Promise.resolve([])),
      topSignals: vi.fn(() => Promise.resolve([])),
      urlFor: () => "http://indiewave.localhost/w1%2Fwaves.vcd",
      viewerAvailable: () => Promise.resolve(true),
      ...over,
    };
  }
  const tab = { id: "waveform:c:/proj/runs/sim/1/waves.vcd", kind: "waveform", title: "waves.vcd", params: { path: `${ROOT}/runs/sim/1/waves.vcd` } };

  it("mounts the viewer in an iframe, publishes its control and drives Surfer through the page", async () => {
    setWaveformBridge(bridgeFor());
    render(<WaveformTab tab={tab} />);
    const frame = (await screen.findByTitle("Waveform viewer")) as HTMLIFrameElement;
    expect(frame.getAttribute("src")).toBe("/surfer/index.html");
    expect(screen.getByText(/runs\/sim\/1\/waves\.vcd/)).toBeTruthy();

    // Play the host page: record what the app posts, answer like Surfer.
    const posted: ToHost[] = [];
    const win = frame.contentWindow!;
    vi.spyOn(win, "postMessage").mockImplementation(((data: { ns: string } & ToHost) => {
      posted.push(data);
      const reply = (payload: unknown) => window.dispatchEvent(new MessageEvent("message", { data: { ns: HOST_NS, kind: "wcp", payload }, source: win }));
      queueMicrotask(() => {
        if (data.kind === "hello") window.dispatchEvent(new MessageEvent("message", { data: { ns: HOST_NS, kind: "ready" }, source: win }));
        else if (data.kind === "load") reply({ type: "event", event: "waveforms_loaded", source: data.url });
        else if (data.kind === "wcp" && data.payload.type === "greeting") reply({ type: "greeting", version: "0", commands: [] });
        else reply({ type: "response", command: "ack" });
      });
    }) as typeof win.postMessage);
    // The control was created before the spy; ask the page to announce itself again.
    window.dispatchEvent(new MessageEvent("message", { data: { ns: HOST_NS, kind: "ready" }, source: win }));

    await waitFor(() => expect(posted.some((m) => m.kind === "load")).toBe(true));
    await waitFor(() => expect(screen.queryByText("Loading the waveform...")).toBeNull());

    fireEvent.change(screen.getByLabelText("Go to time"), { target: { value: "2ns" } });
    fireEvent.click(screen.getByText("Go"));
    await waitFor(() => expect(screen.getByText("Cursor at 2ns")).toBeTruthy());
    const cursor = posted.find((m) => m.kind === "wcp" && m.payload.type === "command" && m.payload.command === "set_cursor");
    expect(cursor).toMatchObject({ payload: { timestamp: 2000 } }); // 2ns of a 1ps tick
    expect(waveformsStore.get().views[tab.id]).toBeTruthy();
  });

  it("a waveform tab opened in the background starts the viewer only once it is shown", async () => {
    // Surfer started in a hidden (zero-width) frame keeps a squeezed side panel for good.
    act(() => tabsStore.set({ tabs: [], activeId: "some-other-tab", dirty: {} }));
    const bridge = bridgeFor();
    setWaveformBridge(bridge);
    render(<WaveformTab tab={tab} />);
    await waitFor(() => expect(bridge.open).toHaveBeenCalled());
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });
    expect(screen.queryByTitle("Waveform viewer")).toBeNull();
    act(() => tabsStore.set({ tabs: [], activeId: tab.id, dirty: {} }));
    expect(await screen.findByTitle("Waveform viewer")).toBeTruthy();
    // Shown once, it stays: switching away hides the tab but keeps the running viewer.
    act(() => tabsStore.set({ tabs: [], activeId: "some-other-tab", dirty: {} }));
    expect(screen.getByTitle("Waveform viewer")).toBeTruthy();
  });

  /** Plays the host page for a mounted viewer; returns what the app posted. */
  function playHost(frame: HTMLIFrameElement): ToHost[] {
    const posted: ToHost[] = [];
    const win = frame.contentWindow!;
    const say = (d: object) => window.dispatchEvent(new MessageEvent("message", { data: { ns: HOST_NS, ...d }, source: win }));
    vi.spyOn(win, "postMessage").mockImplementation(((data: { ns: string } & ToHost) => {
      posted.push(data);
      queueMicrotask(() => {
        if (data.kind === "hello") say({ kind: "ready" });
        else if (data.kind === "load") say({ kind: "wcp", payload: { type: "event", event: "waveforms_loaded", source: data.url } });
        else if (data.kind === "wcp" && data.payload.type === "greeting") say({ kind: "wcp", payload: { type: "greeting", version: "0", commands: [] } });
        else say({ kind: "wcp", payload: { type: "response", command: "ack" } });
      });
    }) as typeof win.postMessage);
    say({ kind: "ready" });
    return posted;
  }

  it("adds the testbench's own signals once the file is loaded", async () => {
    setWaveformBridge(bridgeFor({ topSignals: vi.fn(() => Promise.resolve(["tb.clk", "tb.count"])) }));
    render(<WaveformTab tab={tab} />);
    const posted = playHost((await screen.findByTitle("Waveform viewer")) as HTMLIFrameElement);
    await waitFor(() => expect(posted.find((m) => m.kind === "wcp" && m.payload.type === "command" && m.payload.command === "add_items")).toMatchObject({ payload: { items: ["tb.clk", "tb.count"] } }));
  });

  it("Maximise viewer hides the dock and the inspector; the button, Esc and closing the tab put them back", async () => {
    setWaveformBridge(bridgeFor());
    act(() => layoutStore.set({ ...layoutStore.get(), bottomOpen: true, rightActivity: "inspector" }));
    const { unmount } = render(<WaveformTab tab={tab} />);
    await screen.findByTitle("Waveform viewer");
    fireEvent.click(screen.getByRole("button", { name: /Maximise viewer/ }));
    expect(layoutStore.get()).toMatchObject({ bottomOpen: false, rightActivity: null });
    fireEvent.click(screen.getByRole("button", { name: /Restore panels/ }));
    expect(layoutStore.get()).toMatchObject({ bottomOpen: true, rightActivity: "inspector" });
    fireEvent.click(screen.getByRole("button", { name: /Maximise viewer/ }));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(layoutStore.get()).toMatchObject({ bottomOpen: true, rightActivity: "inspector" });
    fireEvent.click(screen.getByRole("button", { name: /Maximise viewer/ }));
    unmount();
    expect(maximisedStore.get()).toBeNull();
    expect(layoutStore.get()).toMatchObject({ bottomOpen: true, rightActivity: "inspector" });
  });

  it("explains how to install the viewer when it is missing", async () => {
    setWaveformBridge(bridgeFor({ viewerAvailable: () => Promise.resolve(false) }));
    render(<WaveformTab tab={tab} />);
    expect(await screen.findByText("The waveform viewer is not installed")).toBeTruthy();
    expect(screen.getByText("npm run fetch:surfer")).toBeTruthy();
  });

  it("shows why a file cannot be opened", async () => {
    setWaveformBridge(bridgeFor({ open: () => Promise.reject(new Error("secret.txt: only .vcd and .fst waveform files can be opened in the viewer")) }));
    render(<WaveformTab tab={tab} />);
    expect(await screen.findByText("Cannot open this waveform")).toBeTruthy();
    expect(screen.getByText(/only \.vcd and \.fst/)).toBeTruthy();
  });

  it("checks again after the viewer was installed, and tries again after an error", async () => {
    let installed = false;
    let broken = true;
    setWaveformBridge(
      bridgeFor({
        viewerAvailable: () => Promise.resolve(installed),
        open: vi.fn(() => (broken ? Promise.reject(new Error("file is gone")) : Promise.resolve({ token: "w1", name: "waves.vcd", rel: "runs/sim/1/waves.vcd", size: 10, format: "vcd" as const, timescale: "1ps" }))),
      }),
    );
    render(<WaveformTab tab={tab} />);
    await screen.findByText("The waveform viewer is not installed");
    installed = true;
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    expect(await screen.findByText("Cannot open this waveform")).toBeTruthy();
    expect(screen.getByText("file is gone")).toBeTruthy();
    broken = false;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByTitle("Waveform viewer")).toBeTruthy();
  });

  it("shows a loading line with words while the viewer starts, and an empty state with one action when no file is named", async () => {
    setWaveformBridge(bridgeFor({ viewerAvailable: () => new Promise<boolean>(() => undefined) }));
    render(<WaveformTab tab={tab} />);
    expect((await screen.findByRole("status")).textContent).toContain("Starting the viewer...");
    cleanup();
    render(<WaveformTab tab={{ ...tab, params: {} }} />);
    expect(screen.getByText("No waveform selected")).toBeTruthy();
    expect(screen.getAllByRole("button").map((b) => b.textContent)).toEqual(["Run simulation"]);
  });

  it("unpublishes the control when the tab goes away", async () => {
    setWaveformBridge(bridgeFor());
    const { unmount } = render(<WaveformTab tab={tab} />);
    await screen.findByTitle("Waveform viewer");
    await waitFor(() => expect(waveformsStore.get().views[tab.id]).toBeTruthy());
    unmount();
    expect(waveformsStore.get().views[tab.id]).toBeUndefined();
  });
});
