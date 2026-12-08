// The flow page against a fake bridge and the event streams `FakeFlow` produces (fixtures written
// by the Rust tests in app/src-tauri/src/flow.rs): parsing, event ordering, a failed step, a
// cancelled run, rerun-from, the graph and its context menu, the virtualised log, the history diff
// and the Learning-PDK banner. What jsdom cannot show (the graph's real layout, panning) is on the
// manual list in docs/status/6C-flow-graph.md.

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { tabsStore } from "../../core/tabs.ts";
import { ShapeError } from "../../ipc/index.ts";
import { resetEditorState } from "../editor/api.ts";
import { projectStore } from "../project/api.ts";
import { cancelFlow, flowStore, handleFlowEvent, loadFlow, openFlow, pickRun, resetFlow, runFlow, selectStep, toggleSkip } from "./api.ts";
import { setFlowBridge } from "./bridge.ts";
import type { FlowBridge } from "./bridge.ts";
import { FlowTab } from "./FlowTab.tsx";
import { StepInspector } from "../workspaces/synth-impl-analyze/inspectors.tsx";
import { HistoryView } from "./HistoryView.tsx";
import { LogTail } from "./LogTail.tsx";
import { applyEvents, emptyModel, formatDuration, keyMetrics, layout, startRun } from "./model.ts";
import type { FlowModel } from "./model.ts";
import { parseDiff, parseEventPayload, parseFlowEvent, parseInfo, parseRuns } from "./parse.ts";
import type { FlowEvent, FlowEventPayload, FlowInfo, FlowResult, RunDiff, RunEntry } from "./types.ts";

// ---- jsdom has no layout: what React Flow needs from the browser ----------------------------

class FakeResizeObserver {
  private cb: ResizeObserverCallback;
  constructor(cb: ResizeObserverCallback) {
    this.cb = cb;
  }
  observe(target: Element) {
    this.cb([{ target } as ResizeObserverEntry], this as unknown as ResizeObserver);
  }
  unobserve() {}
  disconnect() {}
}
class FakeMatrix {
  m22 = 1;
}
Object.assign(globalThis, { ResizeObserver: FakeResizeObserver, DOMMatrixReadOnly: FakeMatrix });
Object.defineProperties(HTMLElement.prototype, {
  offsetHeight: { configurable: true, get: () => 600 },
  offsetWidth: { configurable: true, get: () => 900 },
});
(SVGElement.prototype as unknown as { getBBox: () => unknown }).getBBox = () => ({ x: 0, y: 0, width: 0, height: 0 });

// ---- fixtures ---------------------------------------------------------------------------

const fixtures = import.meta.glob("./fixtures/*.json", { eager: true, import: "default" });
const fixture = (name: string) => fixtures[`./fixtures/${name}`] as unknown;
const events = (name: string): FlowEventPayload[] => (fixture(name) as unknown[]).map(parseEventPayload);
const evs = (name: string): FlowEvent[] => events(name).map((p) => p.event);
const fabInfo = (): FlowInfo => parseInfo(fixture("info_fab.json"));
const learningInfo = (): FlowInfo => parseInfo(fixture("info_learning.json"));

const ROOT = "/proj";
const STEPS = ["Yosys.Synthesis", "OpenROAD.Floorplan", "OpenROAD.GlobalPlacement", "OpenROAD.CTS", "OpenROAD.DetailedRouting", "Magic.StreamOut", "Magic.DRC", "Netgen.LVS"];

/** The steps `FakeFlow::sample` has (the Rust fixture holds them in `flow_started`). */
const sampleInfo = (): FlowInfo => {
  const started = evs("events_ok.json")[0] as Extract<FlowEvent, { event: "flow_started" }>;
  return { ...fabInfo(), steps: started.steps };
};

const result: FlowResult = { flow: "fake", pdk: "sky130A", ok: true, cancelled: false, summary: "flow finished", run_dir: "/proj/runs/flow/20261130-120000", duration_ms: 1 };

function run(model: FlowModel, name: string, spec = { from: null, to: null, skip: [] as string[] }): FlowModel {
  return applyEvents(startRun(model, spec), evs(name));
}
const states = (m: FlowModel) => STEPS.map((id) => m.nodes[id]?.state);

function fakeBridge(over: Partial<FlowBridge> = {}): FlowBridge {
  return {
    steps: vi.fn(async () => sampleInfo()),
    run: vi.fn(async () => result),
    cancel: vi.fn(async () => true),
    runs: vi.fn(async () => parseRuns(fixture("runs.json"))),
    diff: vi.fn(async () => parseDiff(fixture("diff.json"))),
    last: vi.fn(async () => null),
    onEvent: vi.fn(async () => () => undefined),
    ...over,
  };
}

let bridge: FlowBridge;
const restore = setFlowBridge(fakeBridge());

function installBridge(over: Partial<FlowBridge> = {}) {
  bridge = fakeBridge(over);
  setFlowBridge(bridge);
}

beforeEach(() => {
  projectStore.set({ info: { name: "t", root: ROOT, top: "top", backends: [] }, tree: [], loading: false, error: null });
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
  resetEditorState();
  resetFlow();
  installBridge();
});

afterEach(() => {
  cleanup();
  setFlowBridge(restore);
  projectStore.set({ info: null, tree: [], loading: false, error: null });
});

/** A run whose events the test feeds by hand, like Tauri does. */
function deferredRun() {
  let finish!: (r: FlowResult) => void;
  let fail!: (e: Error) => void;
  const promise = new Promise<FlowResult>((res, rej) => {
    finish = res;
    fail = rej;
  });
  installBridge({ run: vi.fn(() => promise) });
  return { finish, fail };
}

const feed = (name: string, from = 0, to?: number) => {
  const runId = flowStore.get().run!.runId;
  for (const p of events(name).slice(from, to)) handleFlowEvent({ run_id: runId, event: p.event });
};

// ---- parsing ----------------------------------------------------------------------------

describe("parsing what Rust sends", () => {
  it("reads every event of every FakeFlow fixture", () => {
    for (const name of ["events_ok.json", "events_fail.json", "events_cancel.json", "events_rerun_cts.json"]) {
      expect(events(name).length).toBeGreaterThan(5);
    }
    expect(evs("events_ok.json")[0]).toMatchObject({ event: "flow_started", flow: "fake" });
  });

  it("reads the page info, the history and the diff", () => {
    expect(fabInfo()).toMatchObject({ pdk: "sky130A", pdk_class: "Fab", banner: null, manufacturable: true });
    expect(learningInfo()).toMatchObject({ pdk: "asap7", pdk_class: "Learning", manufacturable: false });
    expect(parseRuns(fixture("runs.json")).map((r) => r.status)).toEqual(["failed", "ok"]);
    expect(parseDiff(fixture("diff.json")).metrics.find((m) => m.key === "wns_ns")).toMatchObject({ judgement: "regressed" });
  });

  it("rejects an event it does not know, with the place", () => {
    expect(() => parseFlowEvent({ event: "step_exploded" })).toThrow(ShapeError);
    expect(() => parseFlowEvent({ event: "step_finished", id: "a", state: "weird", duration_ms: 1 })).toThrow(/state/);
  });
});

// ---- the model: ordering, failure, cancel, rerun -----------------------------------------

describe("folding FakeFlow events", () => {
  it("follows a full run in order, one running step at a time, and ends all ok", () => {
    let m = startRun(emptyModel(sampleInfo().steps), { from: null, to: null, skip: [] });
    const seen: string[] = [];
    for (const e of evs("events_ok.json")) {
      m = applyEvents(m, [e]);
      const running = STEPS.filter((id) => m.nodes[id]?.state === "running");
      expect(running.length).toBeLessThanOrEqual(1);
      if (e.event === "step_started") seen.push(e.id);
    }
    expect(seen).toEqual(STEPS);
    expect(states(m)).toEqual(STEPS.map(() => "ok"));
    expect(m.outcome).toEqual({ ok: true, cancelled: false, summary: "flow finished" });
    expect(m.nodes["OpenROAD.CTS"]).toMatchObject({ durationMs: 1500, metrics: { whs_ns: 0.12 } });
    expect(m.nodes["Yosys.Synthesis"]!.artifacts[0]).toMatchObject({ kind: "netlist" });
    expect(m.nodes["Yosys.Synthesis"]!.log).toEqual(["[Yosys.Synthesis] starting", "[Yosys.Synthesis] done"]);
  });

  it("marks the failed step, keeps the earlier ones ok and skips the later ones", () => {
    const m = run(emptyModel(sampleInfo().steps), "events_fail.json");
    expect(states(m)).toEqual(["ok", "ok", "ok", "fail", "skipped", "skipped", "skipped", "skipped"]);
    expect(m.outcome).toMatchObject({ ok: false, cancelled: false, summary: "step OpenROAD.CTS failed" });
    expect(m.nodes["OpenROAD.CTS"]!.diagnostics[0]).toMatchObject({ severity: "error", message: "clock tree failed" });
    expect(m.nodes["OpenROAD.CTS"]!.log.at(-1)).toContain("clock tree failed");
  });

  it("shows a cancelled run: the running step and the rest are skipped, the outcome says cancelled", () => {
    const m = run(emptyModel(sampleInfo().steps), "events_cancel.json");
    expect(states(m)).toEqual(["ok", "ok", "skipped", "skipped", "skipped", "skipped", "skipped", "skipped"]);
    expect(m.outcome).toMatchObject({ ok: false, cancelled: true });
  });

  it("changes only the nodes from CTS on when a run starts at CTS", () => {
    const before = run(emptyModel(sampleInfo().steps), "events_ok.json");
    const spec = { from: "OpenROAD.CTS", to: null, skip: ["Netgen.LVS"] };
    const started = startRun(before, spec);
    // nodes before CTS are the very same objects: untouched
    for (const id of STEPS.slice(0, 3)) expect(started.nodes[id]).toBe(before.nodes[id]);
    expect(STEPS.slice(3).map((id) => started.nodes[id]!.state)).toEqual(STEPS.slice(3).map(() => "pending"));

    const after = applyEvents(started, evs("events_rerun_cts.json"));
    for (const id of STEPS.slice(0, 3)) expect(after.nodes[id]).toBe(before.nodes[id]);
    expect(states(after)).toEqual(["ok", "ok", "ok", "ok", "ok", "ok", "ok", "skipped"]);
  });

  it("leaves the steps after `to` as they were", () => {
    const before = run(emptyModel(sampleInfo().steps), "events_ok.json");
    const started = startRun(before, { from: null, to: "OpenROAD.Floorplan", skip: [] });
    expect(started.nodes["OpenROAD.CTS"]).toBe(before.nodes["OpenROAD.CTS"]);
    const stream: FlowEvent[] = [
      evs("events_ok.json")[0]!,
      { event: "step_started", id: "OpenROAD.GlobalPlacement" },
      { event: "step_finished", id: "OpenROAD.GlobalPlacement", state: "skipped", duration_ms: 0, metrics: {} },
    ];
    expect(applyEvents(started, stream).nodes["OpenROAD.GlobalPlacement"]).toBe(before.nodes["OpenROAD.GlobalPlacement"]);
  });

  it("keeps at most MAX_LOG lines of a chatty step and counts what it dropped", () => {
    let m = startRun(emptyModel(sampleInfo().steps), { from: null, to: null, skip: [] });
    const lines: FlowEvent[] = Array.from({ length: 6200 }, (_, i) => ({ event: "step_log", id: "Yosys.Synthesis", line: `line ${i}` }));
    m = applyEvents(m, lines);
    const n = m.nodes["Yosys.Synthesis"]!;
    expect(n.log).toHaveLength(5000);
    expect(n.logDropped).toBe(1200);
    expect(n.log.at(-1)).toBe("line 6199");
  });

  it("formats the node text and lays 80 steps out in a snake with short edges", () => {
    expect(keyMetrics({ util_pct: 40, area_um2: 4200, wns_ns: 0.35 })).toEqual(["Area 4200 um2", "Utilisation 40 %"]);
    expect(formatDuration(1500)).toBe("1.5 s");
    const steps = Array.from({ length: 12 }, (_, i) => ({ id: `s${i}`, name: `s${i}`, optional: false, description: "" }));
    const p = layout(steps, 5);
    expect(p[4]).toMatchObject({ x: p[0]!.x + 4 * 240, to: "bottom" });
    expect(p[5]).toMatchObject({ x: p[4]!.x, from: "top", to: "left" });
    expect(p[9]!.x).toBe(p[0]!.x);
  });
});

// ---- the api: runs, cancel, errors, history ----------------------------------------------

describe("running the flow", () => {
  it("passes from, to and the skipped optional steps to the bridge and records the outcome", async () => {
    await loadFlow();
    toggleSkip("Netgen.LVS");
    toggleSkip("OpenROAD.CTS"); // not optional: ignored
    expect(flowStore.get().skip).toEqual(["Netgen.LVS"]);
    await runFlow({ from: "OpenROAD.CTS" });
    expect(bridge.run).toHaveBeenCalledWith(expect.objectContaining({ root: ROOT, from: "OpenROAD.CTS", to: null, skip: ["Netgen.LVS"] }));
    expect(flowStore.get().run).toBeNull();
    expect(flowStore.get().model.outcome).toMatchObject({ ok: true });
    expect(bridge.runs).toHaveBeenCalled();
  });

  it("streams events into the nodes while the run is going and ignores other runs' events", async () => {
    const d = deferredRun();
    await loadFlow();
    const p = runFlow();
    await waitFor(() => expect(flowStore.get().run).not.toBeNull());
    feed("events_fail.json", 0, 14); // through the end of GlobalPlacement
    handleFlowEvent({ run_id: "someone-else", event: { event: "step_finished", id: "Yosys.Synthesis", state: "fail", duration_ms: 1, metrics: {} } });
    const nodes = flowStore.get().model.nodes;
    expect(nodes["Yosys.Synthesis"]!.state).toBe("ok");
    expect(nodes["OpenROAD.GlobalPlacement"]!.state).toBe("ok");
    expect(nodes["OpenROAD.CTS"]!.state).toBe("pending");
    feed("events_fail.json", 14);
    d.finish({ ...result, ok: false, summary: "step OpenROAD.CTS failed" });
    await p;
    expect(flowStore.get().model.nodes["OpenROAD.CTS"]!.state).toBe("fail");
    expect(flowStore.get().model.outcome).toMatchObject({ ok: false });
  });

  it("cancels through the bridge with the run's id, and the cancelled run ends cancelled", async () => {
    const d = deferredRun();
    await loadFlow();
    const p = runFlow();
    await waitFor(() => expect(flowStore.get().run).not.toBeNull());
    const id = flowStore.get().run!.runId;
    feed("events_cancel.json", 0, 12);
    await cancelFlow();
    expect(bridge.cancel).toHaveBeenCalledWith(id);
    expect(flowStore.get().run?.cancelling).toBe(true);
    feed("events_cancel.json", 12);
    d.finish({ ...result, ok: false, cancelled: true, summary: "cancelled" });
    await p;
    expect(flowStore.get().model.outcome).toMatchObject({ cancelled: true });
    expect(flowStore.get().model.nodes["OpenROAD.GlobalPlacement"]!.state).toBe("skipped");
  });

  it("shows why a run could not start and lets the next one start", async () => {
    installBridge({ run: vi.fn(async () => Promise.reject(new Error("LibreLane is not available in any backend"))) });
    await loadFlow();
    await runFlow();
    expect(flowStore.get().error).toMatch(/LibreLane is not available/);
    expect(flowStore.get().run).toBeNull();
  });

  it("does not start a second run while one is going", async () => {
    deferredRun();
    await loadFlow();
    void runFlow();
    await waitFor(() => expect(flowStore.get().run).not.toBeNull());
    await runFlow();
    expect(bridge.run).toHaveBeenCalledTimes(1);
  });

  it("shows the newest run made elsewhere (autopilot, CLI) on the page, once, and never over a live run", async () => {
    const events = evs("events_fail.json").filter((e) => e.event !== "flow_started");
    const last = vi.fn(async () => ({ run_dir: "\\proj\\runs\\flow\\20261130-110000", events }));
    installBridge({ last });
    await loadFlow();
    await waitFor(() => expect(flowStore.get().model.outcome).toMatchObject({ ok: false }));
    expect(flowStore.get().model.nodes["OpenROAD.CTS"]!.state).toBe("fail");
    expect(flowStore.get().model.nodes["Yosys.Synthesis"]!.state).toBe("ok");
    await loadFlow(); // the page already shows the newest run (same folder, other slashes)
    expect(last).toHaveBeenCalledTimes(1);

    resetFlow();
    deferredRun();
    await loadFlow();
    void runFlow();
    await waitFor(() => expect(flowStore.get().run).not.toBeNull());
    vi.mocked(bridge.last).mockClear();
    await loadFlow();
    expect(bridge.last).not.toHaveBeenCalled();
  });

  it("compares two picked runs, older first, and drops the comparison when one is unpicked", async () => {
    await loadFlow();
    await waitFor(() => expect(flowStore.get().history).toHaveLength(2));
    await pickRun("flow/20261130-110000");
    expect(bridge.diff).not.toHaveBeenCalled();
    await pickRun("flow/20261130-100000");
    expect(bridge.diff).toHaveBeenCalledWith(ROOT, "flow/20261130-100000", "flow/20261130-110000");
    expect(flowStore.get().diff).not.toBeNull();
    await pickRun("flow/20261130-100000");
    expect(flowStore.get().diff).toBeNull();
  });

  it("opens the tab and reads the steps", async () => {
    openFlow();
    expect(tabsStore.get().tabs.map((t) => t.kind)).toEqual(["flow"]);
    await waitFor(() => expect(flowStore.get().model.steps).toHaveLength(8));
  });
});

// ---- components -------------------------------------------------------------------------

describe("the flow tab", () => {
  async function shown() {
    render(<FlowTab />);
    await screen.findByTestId("step-Yosys.Synthesis");
  }

  it("draws a node per step with optional steps marked", async () => {
    await shown();
    for (const id of STEPS) expect(screen.getByTestId(`step-${id}`)).toBeTruthy();
    const lvs = screen.getByTestId("step-Netgen.LVS");
    expect(within(lvs).getByText("optional")).toBeTruthy();
    expect(within(screen.getByTestId("step-OpenROAD.CTS")).queryByText("optional")).toBeNull();
  });

  it("shows live state, runtime and key metrics on the nodes", async () => {
    await shown();
    act(() => flowStore.set((s) => ({ ...s, model: run(s.model, "events_ok.json") })));
    const cts = screen.getByTestId("step-OpenROAD.CTS");
    expect(cts.getAttribute("data-state")).toBe("ok");
    expect(within(cts).getByText("1.5 s")).toBeTruthy();
    expect(within(cts).getByText("Hold slack 0.12 ns")).toBeTruthy();
  });

  it("runs to here, reruns from here and skips, from the context menu", async () => {
    await shown();
    fireEvent.contextMenu(screen.getByTestId("step-OpenROAD.CTS"));
    fireEvent.click(await screen.findByRole("menuitem", { name: "Run to here" }));
    await waitFor(() => expect(bridge.run).toHaveBeenLastCalledWith(expect.objectContaining({ from: null, to: "OpenROAD.CTS" })));
    await waitFor(() => expect(flowStore.get().run).toBeNull());
    await waitFor(() => expect(flowStore.get().history).toHaveLength(2));

    fireEvent.click(screen.getByRole("button", { name: "Actions for Clock tree synthesis" }));
    fireEvent.click(await screen.findByRole("menuitem", { name: "Rerun from here" }));
    await waitFor(() => expect(bridge.run).toHaveBeenLastCalledWith(expect.objectContaining({ from: "OpenROAD.CTS", to: null })));
    await waitFor(() => expect(flowStore.get().run).toBeNull());

    fireEvent.contextMenu(screen.getByTestId("step-Netgen.LVS"));
    fireEvent.click(await screen.findByRole("menuitem", { name: "Skip this step" }));
    expect(flowStore.get().skip).toEqual(["Netgen.LVS"]);
    expect(within(screen.getByTestId("step-Netgen.LVS")).getByText("skipped by you")).toBeTruthy();
  });

  it("opens the step menu from its Actions button with the keyboard and gives focus back on Escape", async () => {
    await shown();
    const more = screen.getByRole("button", { name: "Actions for Clock tree synthesis" });
    more.focus();
    fireEvent.click(more);
    const first = await screen.findByRole("menuitem", { name: "Run to here" });
    expect(document.activeElement).toBe(first);
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    expect(document.activeElement).toBe(more);
  });

  it("cannot skip a required step and cannot rerun from a step before any run exists", async () => {
    installBridge({ runs: vi.fn(async () => []) });
    await shown();
    fireEvent.contextMenu(screen.getByTestId("step-OpenROAD.CTS"));
    expect((await screen.findByRole("menuitem", { name: "Skip this step" })).hasAttribute("disabled")).toBe(true);
    expect(screen.getByRole("menuitem", { name: "Rerun from here" }).hasAttribute("disabled")).toBe(true);
  });

  it("selects a step on a click and has no drawer of its own (the Implement inspector shows the detail)", async () => {
    await shown();
    act(() => flowStore.set((s) => ({ ...s, model: run(s.model, "events_fail.json") })));
    fireEvent.click(screen.getByTestId("step-OpenROAD.CTS"));
    expect(flowStore.get().selected).toBe("OpenROAD.CTS");
    expect(screen.queryByRole("complementary")).toBeNull();
    expect(screen.queryByRole("log")).toBeNull();
    // The state is an icon and a word on the card, not a colour only.
    const cts = screen.getByTestId("step-OpenROAD.CTS");
    expect(within(cts).getByText("failed")).toBeTruthy();
    expect(cts.querySelector("svg")).not.toBeNull();
  });

  it("keeps the log tail and files reachable: the inspector opens them in a dialog", async () => {
    act(() => flowStore.set((s) => ({ ...s, root: ROOT, model: run(s.model, "events_fail.json") })));
    act(() => selectStep("OpenROAD.CTS"));
    render(<StepInspector />);
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "View log tail" }));
    const dialog = await screen.findByRole("dialog", { name: "Log: Clock tree synthesis" });
    expect(within(dialog).getByRole("log").textContent).toContain("[error] clock tree failed");
    expect(within(dialog).getByText("failed")).toBeTruthy();

    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    act(() => selectStep("Yosys.Synthesis"));
    fireEvent.click(screen.getByRole("button", { name: "View log tail" }));
    expect(within(await screen.findByRole("dialog")).getByText("synth.v")).toBeTruthy();
  });

  it("shows the Learning banner without any tapeout wording, and none for a Fab PDK", async () => {
    installBridge({ steps: vi.fn(async () => ({ ...learningInfo(), steps: sampleInfo().steps })) });
    render(<FlowTab />);
    const note = await screen.findByRole("note");
    expect(note.textContent).toBe("Predictive PDK, not manufacturable");
    expect(document.body.textContent).not.toMatch(/tape-?out|manufacturing[- ]ready/i);
    cleanup();

    installBridge();
    render(<FlowTab />);
    await screen.findByTestId("step-Yosys.Synthesis");
    expect(screen.queryByRole("note")).toBeNull();
  });
});

describe("the states of the flow tab", () => {
  it("asks to open a project, with one action, when there is none", () => {
    projectStore.set({ info: null, tree: [], loading: false, error: null });
    render(<FlowTab />);
    expect(screen.getByText("No project is open")).toBeTruthy();
    expect(screen.getAllByRole("button").map((b) => b.textContent)).toEqual(["Open project"]);
  });

  it("says it is reading the steps while the bridge answers", async () => {
    installBridge({ steps: vi.fn(() => new Promise<FlowInfo>(() => undefined)) });
    render(<FlowTab />);
    expect(await screen.findByText("Reading the flow steps")).toBeTruthy();
  });

  it("explains a project with no steps and reloads on the button", async () => {
    installBridge({ steps: vi.fn(async () => ({ ...fabInfo(), steps: [] })) });
    render(<FlowTab />);
    expect(await screen.findByText("No steps to show")).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: "Reload the steps" }).at(-1)!);
    await waitFor(() => expect(bridge.steps).toHaveBeenCalledTimes(2));
  });

  it("shows why the steps could not be read, in words, with a way to retry", async () => {
    installBridge({ steps: vi.fn(async () => Promise.reject(new Error("indie.toml: unknown PDK foo"))) });
    render(<FlowTab />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("unknown PDK foo");
    fireEvent.click(within(alert).getByRole("button", { name: "Reload the steps" }));
    await waitFor(() => expect(bridge.steps).toHaveBeenCalledTimes(2));
  });
});

describe("the log tail", () => {
  it("keeps only the visible rows in the DOM and follows the tail", () => {
    const lines = Array.from({ length: 10000 }, (_, i) => `line ${i}`);
    const { rerender } = render(<LogTail lines={lines} />);
    const rows = screen.getByRole("log").querySelectorAll(".flow-log__row");
    expect(rows.length).toBeGreaterThan(10);
    expect(rows.length).toBeLessThan(80);
    expect(screen.getByText("line 9999")).toBeTruthy();
    expect(screen.queryByText("line 0")).toBeNull();
    rerender(<LogTail lines={[...lines, "line 10000"]} />);
    expect(screen.getByText("line 10000")).toBeTruthy();
  });

  it("stops following when the user scrolls up", () => {
    const lines = Array.from({ length: 1000 }, (_, i) => `line ${i}`);
    const { rerender } = render(<LogTail lines={lines} />);
    const log = screen.getByRole("log");
    Object.defineProperty(log, "scrollHeight", { configurable: true, value: 18000 });
    Object.defineProperty(log, "clientHeight", { configurable: true, value: 240 });
    log.scrollTop = 0;
    fireEvent.scroll(log);
    rerender(<LogTail lines={[...lines, "line 1000"]} />);
    expect(screen.getByText("line 0")).toBeTruthy();
    expect(screen.queryByText("line 1000")).toBeNull();
  });
});

describe("the run history sidebar", () => {
  it("lists the runs and shows the metric diff of two picked runs with words, not only colour", async () => {
    render(<HistoryView />);
    const boxA = await screen.findByRole("checkbox", { name: "Compare flow/20261130-100000" });
    const boxB = screen.getByRole("checkbox", { name: "Compare flow/20261130-110000" });
    expect(screen.getByText("failed")).toBeTruthy();
    await act(async () => {
      fireEvent.click(boxA);
    });
    await act(async () => {
      fireEvent.click(boxB);
    });
    const table = await screen.findByLabelText("Comparison of the two runs");
    const wns = within(table).getByText("Setup slack (WNS)").closest("tr")!;
    expect(wns.textContent).toContain("worse");
    expect(wns.textContent).toContain("0.35");
    expect(wns.textContent).toContain("-0.12");
    expect(within(table).queryByText("Duration")).toBeNull(); // unchanged rows are hidden
    expect(table.textContent).toContain("status: ok to failed");
  });

  it("explains an empty history", async () => {
    installBridge({ runs: vi.fn(async () => [] as RunEntry[]) });
    render(<HistoryView />);
    expect(await screen.findByText("No flow runs yet.")).toBeTruthy();
  });

  it("shows why the history could not be read", async () => {
    installBridge({ runs: vi.fn(async () => Promise.reject(new Error("runs dir unreadable"))) });
    render(<HistoryView />);
    expect((await screen.findByRole("alert")).textContent).toContain("runs dir unreadable");
  });
});

describe("types stay in step with Rust", () => {
  it("the diff fixture parses to the shape the table reads", () => {
    const d: RunDiff = parseDiff(fixture("diff.json"));
    expect(d.a.id).toBe("flow/20261130-100000");
    expect(d.metrics.every((m) => typeof m.unit === "string")).toBe(true);
  });
});
