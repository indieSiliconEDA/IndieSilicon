// The Synthesize, Implement and Analyze browsers and inspectors, against the fixtures the viewers
// already use: FakeFlow event streams (flow/fixtures), real Yosys netlists (schematic/fixtures), the
// signoff reports Rust writes (signoff/fixtures) and the project summary (ipc/fixtures).

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../../agent/api.ts", () => ({ askAgent: vi.fn(() => Promise.resolve()) }));
vi.mock("../../editor/api.ts", async (orig) => ({ ...(await orig<typeof import("../../editor/api.ts")>()), openFile: vi.fn(async () => undefined) }));

import { resetRegistry, registerFeature } from "../../../core/registry.ts";
import { tabsStore } from "../../../core/tabs.ts";
import { parseProjectStatus, parseProjectSummary, setApi } from "../../../ipc/index.ts";
import type { IndieApi, ProjectSummary } from "../../../ipc/index.ts";
import { askAgent } from "../../agent/api.ts";
import { openFile } from "../../editor/api.ts";
import { flowStore, resetFlow } from "../../flow/api.ts";
import { setFlowBridge } from "../../flow/bridge.ts";
import type { FlowBridge } from "../../flow/bridge.ts";
import { applyEvents, emptyModel, startRun } from "../../flow/model.ts";
import { parseEventPayload, parseInfo, parseRuns } from "../../flow/parse.ts";
import type { FlowEvent, FlowInfo, FlowResult } from "../../flow/types.ts";
import { summaryStore } from "../../home/api.ts";
import { projectStore } from "../../project/api.ts";
import { resetSchematic, schematicStore } from "../../schematic/api.ts";
import { setSchematicBridge } from "../../schematic/bridge.ts";
import { counterData, wrapData } from "../../schematic/testData.ts";
import { resetSignoffState, signoffStore } from "../../signoff/api.ts";
import { setSignoffBridge } from "../../signoff/bridge.ts";
import { parseReport } from "../../signoff/parse.ts";
import { SignoffReportView } from "../../signoff/SignoffView.tsx";
import type { SignoffReport } from "../../signoff/types.ts";
import { selectCheck } from "../../signoff/selection.ts";
import { statusStore } from "../../stages/api.ts";
import { checkFacts, layoutTarget } from "./checkSubject.ts";
import { CheckInspector, StepInspector, SynthesisInspector, explainLines } from "./inspectors.tsx";
import { SignoffBrowser } from "./SignoffBrowser.tsx";
import { SynthesisBrowser } from "./SynthesisBrowser.tsx";
import { TasksPanel, TasksView } from "./TasksPanel.tsx";

const ROOT = "/proj";

// ---- fixtures ---------------------------------------------------------------------------

const flowFiles = import.meta.glob("../../flow/fixtures/*.json", { eager: true, import: "default" });
const flowFx = (name: string): unknown => flowFiles[`../../flow/fixtures/${name}`];
const evs = (name: string): FlowEvent[] => (flowFx(name) as unknown[]).map(parseEventPayload).map((p) => p.event);
const started = evs("events_ok.json")[0] as Extract<FlowEvent, { event: "flow_started" }>;
const info: FlowInfo = { ...parseInfo(flowFx("info_fab.json")), steps: started.steps };

const signoffFiles = import.meta.glob("../../signoff/fixtures/*.json", { eager: true, import: "default" });
const report = (name: string): SignoffReport => parseReport(signoffFiles[`../../signoff/fixtures/${name}`]);

const ipcFiles = import.meta.glob("../../../ipc/fixtures/*.json", { eager: true, import: "default" });
const ipcFx = (name: string): unknown => ipcFiles[`../../../ipc/fixtures/${name}`];
const summary = (kind: string): ProjectSummary => parseProjectSummary(ipcFx(`project_summary_${kind}.json`));

/** Every kind green on a Learning PDK (the fixture the signoff page tests use). */
function learningAllGreen(): SignoffReport {
  return {
    run_dir: "/runs/flow/20261130-111347",
    pdk: "asap7",
    pdk_class: "Learning",
    manufacturable: false,
    ready: false,
    blockers: ["the PDK class is Learning: designs on it cannot be manufactured"],
    notes: [],
    checks: (["sta", "drc", "lvs", "antenna", "max_slew_cap_fanout", "ir_drop", "power"] as const).map((kind) => ({ kind, status: "pass", summary: "clean", details: null, source_reports: [] })),
  };
}

const result: FlowResult = { flow: "fake", pdk: "sky130A", ok: true, cancelled: false, summary: "flow finished", run_dir: "/proj/runs/flow/20261130-120000", duration_ms: 1 };

function fakeFlow(): FlowBridge {
  return {
    steps: vi.fn(async () => info),
    run: vi.fn(async () => result),
    cancel: vi.fn(async () => true),
    runs: vi.fn(async () => parseRuns(flowFx("runs.json"))),
    last: vi.fn(async () => null),
    diff: vi.fn(async () => {
      throw new Error("no diff");
    }),
    onEvent: vi.fn(async () => () => undefined),
  };
}

/** The flow page as it is after `events` of a run that started at the first step. */
function showRun(events: FlowEvent[]) {
  act(() =>
    flowStore.set((s) => ({
      ...s,
      root: ROOT,
      info,
      model: applyEvents(startRun(emptyModel(info.steps), { from: null, to: null, skip: [] }), events),
    })),
  );
}
const upTo = (name: string, pred: (e: FlowEvent) => boolean): FlowEvent[] => {
  const all = evs(name);
  return all.slice(0, all.findIndex(pred) + 1);
};
const row = (stepName: string): HTMLElement => screen.getByText(stepName).closest("li")!;

let flowBridge: FlowBridge;
const restoreFlow = setFlowBridge(fakeFlow());

beforeEach(() => {
  projectStore.set({ info: { name: "t", root: ROOT, top: "top", backends: [] }, tree: [], loading: false, error: null });
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
  resetFlow();
  resetSchematic();
  resetSignoffState();
  summaryStore.set(null);
  statusStore.set(parseProjectStatus(ipcFx("project_status_mixed.json")));
  flowBridge = fakeFlow();
  setFlowBridge(flowBridge);
  setApi({ projectSummary: vi.fn(async () => summary("mixed")) } as unknown as IndieApi);
});

afterEach(() => {
  cleanup();
  resetRegistry();
  vi.mocked(askAgent).mockClear();
  vi.mocked(openFile).mockClear();
  projectStore.set({ info: null, tree: [], loading: false, error: null });
  setFlowBridge(restoreFlow);
});

// ---- Implement: the Tasks checklist -------------------------------------------------------

describe("Tasks panel", () => {
  it("shows pending, running, done, warnings, failed and skipped steps as icon plus word", async () => {
    showRun([]);
    render(<TasksPanel />);
    const stepNames = info.steps.map((s) => s.name);
    for (const n of stepNames) expect(within(row(n)).getByText("pending")).toBeTruthy();

    // running: the fixture stopped when CTS starts
    showRun(upTo("events_ok.json", (e) => e.event === "step_started" && e.id === "OpenROAD.CTS"));
    expect(within(row("Synthesis")).getByText("done")).toBeTruthy();
    expect(within(row("Clock tree synthesis")).getByText("running")).toBeTruthy();
    expect(within(row("Detailed routing")).getByText("pending")).toBeTruthy();

    // failed and skipped: the failing fixture
    showRun(evs("events_fail.json"));
    expect(within(row("Clock tree synthesis")).getByText("failed")).toBeTruthy();
    expect(within(row("Detailed routing")).getByText("skipped")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toContain("Failed: step OpenROAD.CTS failed");

    // warnings: FakeFlow has no warn step, so the first finish of the ok stream is rewritten (synthetic)
    const warn = evs("events_ok.json").map((e) => (e.event === "step_finished" && e.id === "OpenROAD.Floorplan" ? { ...e, state: "warn" as const } : e));
    showRun(warn);
    expect(within(row("Floorplan")).getByText("warnings")).toBeTruthy();
    // every state has an icon (an svg) next to its word
    expect(row("Floorplan").querySelector(".ws-state svg")).not.toBeNull();
  });

  it("a step the user skips reads as skipped before the run", async () => {
    render(<TasksPanel />);
    await waitFor(() => expect(flowBridge.steps).toHaveBeenCalled());
    fireEvent.click(screen.getByRole("button", { name: "Skip DRC" }));
    expect(flowStore.get().skip).toEqual(["Magic.DRC"]);
    expect(within(row("DRC")).getByText("skipped")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Include DRC again" }).getAttribute("aria-pressed")).toBe("true");
    // a required step cannot be skipped, and says why
    const required = screen.getByRole("button", { name: "Skip Synthesis" });
    expect(required.hasAttribute("disabled")).toBe(true);
    expect(required.getAttribute("title")).toBe("Only optional steps can be skipped");
  });

  it("Run to here, Rerun from here and Skip call the flow commands the graph calls", async () => {
    render(<TasksPanel />);
    await waitFor(() => expect(flowStore.get().history).toHaveLength(2));

    fireEvent.click(screen.getByRole("button", { name: "Run to Clock tree synthesis" }));
    await waitFor(() => expect(flowBridge.run).toHaveBeenLastCalledWith(expect.objectContaining({ root: ROOT, from: null, to: "OpenROAD.CTS", skip: [] })));
    await waitFor(() => expect(flowStore.get().run).toBeNull());

    fireEvent.click(screen.getByRole("button", { name: "Rerun from Clock tree synthesis" }));
    await waitFor(() => expect(flowBridge.run).toHaveBeenLastCalledWith(expect.objectContaining({ from: "OpenROAD.CTS", to: null, skip: [] })));
    await waitFor(() => expect(flowStore.get().run).toBeNull());

    fireEvent.click(screen.getByRole("button", { name: "Skip LVS" }));
    fireEvent.click(screen.getByRole("button", { name: "Run flow" }));
    await waitFor(() => expect(flowBridge.run).toHaveBeenLastCalledWith(expect.objectContaining({ from: null, to: null, skip: ["Netgen.LVS"] })));
  });

  it("rerun from a later step needs an earlier run; everything is disabled while a run is in progress", async () => {
    flowBridge = { ...fakeFlow(), runs: vi.fn(async () => []) };
    setFlowBridge(flowBridge);
    render(<TasksPanel />);
    await waitFor(() => expect(flowBridge.runs).toHaveBeenCalled());
    expect(screen.getByRole("button", { name: "Rerun from Clock tree synthesis" }).hasAttribute("disabled")).toBe(true);
    expect(screen.getByRole("button", { name: "Rerun from Synthesis" }).hasAttribute("disabled")).toBe(false);

    act(() => flowStore.set((s) => ({ ...s, run: { runId: "r1", cancelling: false } })));
    expect(screen.getByRole("button", { name: "Run to Clock tree synthesis" }).hasAttribute("disabled")).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: /Cancel/ }));
    await waitFor(() => expect(flowBridge.cancel).toHaveBeenCalledWith("r1"));
  });

  it("selecting a row selects the step (the inspector and the graph follow)", () => {
    showRun([]);
    render(<TasksPanel />);
    fireEvent.click(row("Clock tree synthesis").querySelector<HTMLElement>(".ws-row__main")!);
    expect(flowStore.get().selected).toBe("OpenROAD.CTS");
    expect(row("Clock tree synthesis").getAttribute("data-selected")).toBe("true");
  });

  it("has the run history below the checklist, and asks to open a project when there is none", () => {
    const { unmount } = render(<TasksView />);
    expect(screen.getByRole("list", { name: "Flow steps" })).toBeTruthy();
    expect(screen.getByText("Flow runs")).toBeTruthy();
    unmount();
    act(() => projectStore.set({ info: null, tree: [], loading: false, error: null }));
    render(<TasksPanel />);
    expect(screen.getByText("No project open")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Open project" })).toBeTruthy();
  });

  it("is operable from the keyboard: native buttons in tab order, each with a name", () => {
    showRun([]);
    render(<TasksPanel />);
    const buttons = screen.getAllByRole("button");
    expect(buttons.length).toBeGreaterThan(info.steps.length * 3);
    for (const b of buttons) {
      expect(b.tagName).toBe("BUTTON");
      expect(b.tabIndex).toBeGreaterThanOrEqual(0);
      expect((b.getAttribute("aria-label") ?? b.textContent ?? "").trim()).not.toBe("");
    }
    const first = screen.getByRole("button", { name: "Run to Synthesis" });
    first.focus();
    expect(document.activeElement).toBe(first);
  });
});

describe("step inspector", () => {
  it("says what to do when nothing is selected", async () => {
    render(<StepInspector />);
    expect(screen.getByText("No step selected")).toBeTruthy();
    await waitFor(() => expect(screen.getByRole("button", { name: "Run flow" }).hasAttribute("disabled")).toBe(true));
    act(() => flowStore.set((s) => ({ ...s, root: ROOT, info, model: emptyModel(info.steps) })));
    fireEvent.click(screen.getByRole("button", { name: "Run flow" }));
    await waitFor(() => expect(flowBridge.run).toHaveBeenCalled());
  });

  it("describes the selected step: state word, runtime, metrics, problems, log", () => {
    showRun(evs("events_fail.json"));
    act(() => flowStore.set((s) => ({ ...s, selected: "OpenROAD.CTS" })));
    render(<StepInspector />);
    expect(screen.getByRole("heading", { name: "Clock tree synthesis" })).toBeTruthy();
    expect(screen.getByText("failed")).toBeTruthy();
    expect(screen.getByText("1.5 s")).toBeTruthy();
    expect(screen.getByText("Problems (1)")).toBeTruthy();
    expect(screen.getByText("clock tree failed")).toBeTruthy();
    expect(screen.getByText("none reported")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Open log" }));
    expect(openFile).toHaveBeenCalledWith("/proj/runs/flow/20261130-120000/log.txt");
  });

  it("lists the metrics a step reported and the step's own log file when it has one", () => {
    const events: FlowEvent[] = [...evs("events_ok.json"), { event: "artifact", id: "Yosys.Synthesis", kind: "log", path: "/proj/runs/flow/x/synth.log" }];
    showRun(events);
    act(() => flowStore.set((s) => ({ ...s, selected: "Yosys.Synthesis" })));
    render(<StepInspector />);
    expect(screen.getByText("4200 um2")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Open log" }));
    expect(openFile).toHaveBeenCalledWith("/proj/runs/flow/x/synth.log");
  });

  it("shows the known-cause lines only when the step's log or problems carry them", () => {
    expect(explainLines(["starting", "Likely cause: The cells do not fit", "  Try FP_CORE_UTIL: lower it"], ["x"])).toEqual(["Likely cause: The cells do not fit", "Try FP_CORE_UTIL: lower it"]);
    showRun([...evs("events_fail.json").slice(0, -6), { event: "step_log", id: "OpenROAD.CTS", line: "Likely cause: The cells do not fit" }, ...evs("events_fail.json").slice(-6)]);
    act(() => flowStore.set((s) => ({ ...s, selected: "OpenROAD.CTS" })));
    render(<StepInspector />);
    expect(screen.getByRole("region", { name: "Known cause" }).textContent).toContain("The cells do not fit");
  });
});

// ---- Synthesize ---------------------------------------------------------------------------

describe("Synthesis browser and inspector", () => {
  const load = (data = counterData()) => act(() => schematicStore.set((s) => ({ ...s, status: "ready", data, root: ROOT, trail: [data.index.top!] })));

  it("shows the last synthesis from the project summary, with dashes for what the core did not report", async () => {
    render(<SynthesisBrowser />);
    const last = screen.getByRole("region", { name: "Last synthesis" });
    await waitFor(() => expect(within(last).getByText("1204")).toBeTruthy());
    expect(within(last).getByText("Area").nextSibling?.textContent).toBe("—"); // area_um2 is null in the mixed fixture
    expect(within(last).getByText("synth/20261126-100000")).toBeTruthy();
    expect(within(last).getByText("Passing")).toBeTruthy();
  });

  it("builds the schematic on its own when there is none (once: a failure is not retried), then lists the module hierarchy", async () => {
    const generate = vi.fn(async () => {
      throw new Error("no yosys here");
    });
    setSchematicBridge({ generate, cancel: vi.fn(async () => true) });
    const w = window as unknown as Record<string, unknown>;
    w.__TAURI_INTERNALS__ = {}; // the desktop app: there is a Yosys to ask
    try {
      render(<SynthesisBrowser />);
      await waitFor(() => expect(schematicStore.get().status).toBe("error"));
    } finally {
      delete w.__TAURI_INTERNALS__;
    }
    expect(generate).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "Build schematic" })).toBeTruthy();

    load(wrapData());
    const tree = await screen.findByRole("list", { name: "Module hierarchy" });
    expect(within(tree).getByText("wrap")).toBeTruthy();
    // the child module is listed under its instance, with its cell count
    fireEvent.click(within(tree).getByRole("button", { name: /u_cnt/ }));
    expect(tabsStore.get().tabs.some((t) => t.id === "schematic")).toBe(true);
    expect(schematicStore.get().trail).toHaveLength(2);
    expect(within(tree).getAllByRole("button").some((b) => b.getAttribute("aria-current") === "true")).toBe(true);
  });

  it("the inspector says what to do with no selection, and describes a cell, a port and a net", () => {
    const { unmount } = render(<SynthesisInspector />);
    expect(screen.getByText("Nothing selected")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Build schematic" })).toBeTruthy();
    unmount();

    load();
    const view = render(<SynthesisInspector />);
    expect(screen.getByRole("button", { name: "Show the schematic" })).toBeTruthy();

    act(() => schematicStore.set((s) => ({ ...s, selected: { kind: "cell", name: "$procdff$8" } })));
    expect(screen.getByRole("heading", { name: "$procdff$8" })).toBeTruthy();
    expect(screen.getByText("$dff")).toBeTruthy();
    expect(screen.getByText("rtl/counter.v:11")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Show in editor" }));
    expect(openFile).toHaveBeenCalledWith(expect.stringMatching(/rtl[\\/]counter\.v$/), expect.objectContaining({ line: 11 }));

    act(() => schematicStore.set((s) => ({ ...s, selected: { kind: "cell", name: "clk" } })));
    expect(screen.getByText("input")).toBeTruthy(); // a port

    act(() => schematicStore.set((s) => ({ ...s, selected: { kind: "net", name: "count" } })));
    expect(screen.getByText("Net")).toBeTruthy();
    expect(screen.getByText("Bits").nextSibling?.textContent).toBe("8");
    vi.mocked(openFile).mockClear();
    fireEvent.click(screen.getByRole("button", { name: "Show in editor" }));
    expect(openFile).toHaveBeenCalledTimes(1);
    view.unmount();
  });

  it("an instance offers to open its module; a cell without a source has the button disabled", () => {
    load(wrapData());
    act(() => schematicStore.set((s) => ({ ...s, selected: { kind: "cell", name: "u_cnt" } })));
    render(<SynthesisInspector />);
    expect(screen.getByText("Instance of")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Open module" }));
    expect(schematicStore.get().trail).toHaveLength(2);

    const data = counterData();
    data.index.modules[0]!.cells[0]!.src = [];
    load(data);
    act(() => schematicStore.set((s) => ({ ...s, selected: { kind: "cell", name: data.index.modules[0]!.cells[0]!.name } })));
    expect(screen.getByRole("button", { name: "Show in editor" }).hasAttribute("disabled")).toBe(true);
    expect(screen.getByText("none (Yosys made it)")).toBeTruthy();
  });
});

// ---- Analyze ------------------------------------------------------------------------------

describe("Signoff browser and inspector", () => {
  const open = vi.fn();
  const give = (r: SignoffReport) => act(() => signoffStore.set((s) => ({ ...s, report: r })));
  beforeEach(() => {
    open.mockClear();
    registerFeature({ id: "stub", commands: [{ id: "signoff.open", title: "open", run: open }] });
    setSignoffBridge({ collect: vi.fn(async () => report("report_fail.json")) });
  });

  it("lists the checks of the latest run by kind and corner, each with a state word", () => {
    give(report("report_fail.json"));
    render(<SignoffBrowser />);
    const sta = screen.getByRole("region", { name: "Timing (STA)" });
    expect(within(sta).getByRole("button", { name: /nom_ss_100C_1v60/ }).textContent).toContain("Fail");
    expect(within(sta).getByRole("button", { name: /nom_tt_025C_1v80/ })).toBeTruthy();
    expect(within(screen.getByRole("region", { name: "DRC" })).getAllByRole("button").map((b) => b.textContent)).toEqual([expect.stringContaining("magic"), expect.stringContaining("klayout")]);
    expect(within(screen.getByRole("region", { name: "Power" })).getByRole("button").textContent).toContain("Pass");
    expect(within(screen.getByRole("region", { name: "Shuttle precheck" })).getByRole("button").textContent).toContain("Not run");
  });

  it("choosing a check drives the signoff page and the inspector", () => {
    const r = report("report_fail.json");
    give(r);
    render(
      <>
        <SignoffBrowser />
        <SignoffReportView report={r} />
        <CheckInspector />
      </>,
    );
    const inBrowser = (region: string) => within(screen.getByRole("region", { name: region }));
    // the default is the first card that needs attention (the page's own rule)
    expect(screen.getByRole("heading", { name: "Timing (STA) (nom_ss_100C_1v60)", level: 2 })).toBeTruthy();

    fireEvent.click(inBrowser("DRC").getByRole("button", { name: /magic/ }));
    expect(open).toHaveBeenCalled();
    expect(screen.getByRole("heading", { name: "DRC (magic)", level: 3 })).toBeTruthy(); // the page
    expect(screen.getByRole("heading", { name: "DRC (magic)", level: 2 })).toBeTruthy(); // the inspector
    expect(inBrowser("DRC").getByRole("button", { name: /magic/ }).getAttribute("aria-pressed")).toBe("true");

    fireEvent.click(inBrowser("Timing (STA)").getByRole("button", { name: /nom_tt_025C_1v80/ }));
    expect((screen.getByRole("combobox", { name: "Corner" }) as HTMLSelectElement).value).toBe("nom_tt_025C_1v80");
    expect(screen.getByRole("heading", { name: "Timing (STA) (nom_tt_025C_1v80)", level: 2 })).toBeTruthy();
  });

  it("the inspector shows the summary and top issues, Explain asks the agent, Show in layout uses the page's wiring", () => {
    give(report("report_fail.json"));
    const onShowInLayout = vi.fn();
    const onShowPathInLayout = vi.fn();
    const { container } = render(<CheckInspector onShowInLayout={onShowInLayout} onShowPathInLayout={onShowPathInLayout} />);
    const inspector = within(container);
    // timing (the default selection): facts, worst paths, and the path in the layout
    expect(inspector.getByText("Setup worst slack")).toBeTruthy();
    expect(inspector.getByRole("region", { name: "Top issues" }).querySelectorAll("li").length).toBeGreaterThan(0);
    fireEvent.click(inspector.getByRole("button", { name: "Show in layout" }));
    expect(onShowPathInLayout).toHaveBeenCalledWith(expect.arrayContaining([expect.any(String)]));

    act(() => selectCheck("drc", "magic"));
    expect(inspector.getAllByText(/Metal1 spacing/).length).toBeGreaterThan(0);
    fireEvent.click(inspector.getByRole("button", { name: "Show in layout" }));
    expect(onShowInLayout).toHaveBeenCalledWith(expect.any(String), expect.arrayContaining([expect.any(Number)]));
    // LVS points at nothing in the layout: the button says so
    act(() => selectCheck("lvs"));
    expect(inspector.getByRole("button", { name: "Show in layout" }).hasAttribute("disabled")).toBe(true);

    fireEvent.click(inspector.getByRole("button", { name: "Explain" }));
    expect(askAgent).toHaveBeenCalledTimes(1);
    expect(vi.mocked(askAgent).mock.calls[0]![0]).toContain("LVS");
  });

  it("has an empty state with one next action in both places, and reads the reports from it", async () => {
    const { container } = render(<CheckInspector />);
    expect(screen.getByText("No check to show")).toBeTruthy();
    fireEvent.click(within(container).getByRole("button", { name: "Read reports" }));
    await waitFor(() => expect(signoffStore.get().report?.pdk).toBe("sky130A"));
    expect(screen.queryByRole("button", { name: "Read reports" })).toBeNull();
    expect(within(container).getByRole("heading", { level: 2 })).toBeTruthy();
  });

  it("the browser reads the reports when it opens and has no report yet", async () => {
    render(<SignoffBrowser />);
    expect(await screen.findByRole("region", { name: "Timing (STA)" })).toBeTruthy();
  });

  it("facts and layout targets are read from the details the page reads", () => {
    const r = report("report_fail.json");
    const sta = r.checks.find((c) => c.kind === "sta")!;
    expect(checkFacts(sta).facts.map((f) => f.label)).toContain("Setup worst slack");
    expect(layoutTarget(sta)).toMatchObject({ kind: "path" });
    expect(layoutTarget(r.checks.find((c) => c.kind === "drc")!)).toMatchObject({ kind: "drc" });
    expect(layoutTarget(r.checks.find((c) => c.kind === "lvs")!)).toBeNull();
    expect(checkFacts(r.checks.find((c) => c.kind === "power")!).facts[0]).toMatchObject({ label: "Total" });
  });
});

// ---- Rule 5 -------------------------------------------------------------------------------

describe("Learning PDK wording", () => {
  const FORBIDDEN = /tapeout|tape-out|manufactur|production|ready|shuttle|precheck|sign-?off ready/i;

  /** Browser and inspector text (and accessible names) with every check selected in turn. */
  function scan(r: SignoffReport): string {
    registerFeature({ id: "stub", commands: [{ id: "signoff.open", title: "open", run: () => undefined }] });
    act(() => signoffStore.set((s) => ({ ...s, report: r })));
    const { container } = render(
      <>
        <SignoffBrowser />
        <CheckInspector onShowInLayout={() => undefined} onShowPathInLayout={() => undefined} />
      </>,
    );
    const seen: string[] = [];
    const grab = () => {
      seen.push(container.textContent ?? "");
      for (const el of container.querySelectorAll("[aria-label],[title]")) seen.push(el.getAttribute("aria-label") ?? "", el.getAttribute("title") ?? "");
    };
    grab();
    for (const b of screen.getAllByRole("button", { pressed: false })) {
      if (!b.closest(".ws-row")) continue;
      fireEvent.click(b);
      grab();
    }
    return seen.join("\n");
  }

  it("the Analyze browser and inspector never say tapeout or ready on an all-green Learning report", () => {
    const text = scan(learningAllGreen());
    expect(text).toContain("Pass");
    expect(text).not.toMatch(FORBIDDEN);
  });

  it("the Rust Learning report (which carries a shuttle precheck) lists no precheck and no readiness wording", () => {
    const r = report("report_learning.json");
    expect(r.checks.some((c) => c.kind === "precheck")).toBe(true);
    const text = scan(r);
    expect(text).not.toMatch(FORBIDDEN);
  });

  it("the Synthesize and Implement panels carry none either, with a Learning PDK open", async () => {
    statusStore.set(parseProjectStatus(ipcFx("project_status_learning.json")));
    setApi({ projectSummary: vi.fn(async () => summary("learning")) } as unknown as IndieApi);
    flowBridge = { ...fakeFlow(), steps: vi.fn(async () => ({ ...parseInfo(flowFx("info_learning.json")), steps: started.steps })) };
    setFlowBridge(flowBridge);
    act(() => schematicStore.set((s) => ({ ...s, status: "ready", data: counterData(), root: ROOT, trail: ["counter"], selected: { kind: "cell", name: "$procdff$8" } })));
    showRun(evs("events_ok.json"));
    act(() => flowStore.set((s) => ({ ...s, selected: "OpenROAD.CTS" })));
    const { container } = render(
      <>
        <SynthesisBrowser />
        <SynthesisInspector />
        <TasksView />
        <StepInspector />
      </>,
    );
    await waitFor(() => expect(container.textContent).toContain("96"));
    expect(container.textContent).not.toMatch(FORBIDDEN);
  });
});
