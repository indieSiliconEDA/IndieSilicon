// The layout feature against a fake bridge (no KLayout, no Tauri). The Rust side of every
// command is covered by `app/src-tauri/src/layout/tests.rs` with a fake KLayout bridge server.

import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../editor/api.ts", () => ({ openFile: vi.fn(() => Promise.resolve()) }));

import { tabsStore } from "../../core/tabs.ts";
import { openFile } from "../editor/api.ts";
import { setFlowBridge } from "../flow/bridge.ts";
import type { FlowBridge } from "../flow/bridge.ts";
import { projectStore } from "../project/api.ts";
import { parseReport } from "../signoff/parse.ts";
import { staPaths } from "../signoff/model.ts";
import { SignoffReportView } from "../signoff/SignoffView.tsx";
import {
  clearThumbnails,
  layoutStore,
  openRun,
  openSelectionSource,
  parseSource,
  pollOnce,
  resetLayoutState,
  showDrcInLayout,
  showPathInLayout,
} from "./api.ts";
import { setLayoutBridge } from "./bridge.ts";
import type { LayoutBridge } from "./bridge.ts";
import { parseOpen, parsePath, parsePolled } from "./parse.ts";
import { LayoutView } from "./LayoutView.tsx";
import type { Picked, Rect } from "./types.ts";

const ROOT = "F:/proj";
const RUN = "F:/proj/runs/flow/r1";

const shown = { by: "marker" as const, area: [1, 2, 3, 4] as Rect, viewport: [0, 0, 9, 9] as Rect, note: null };

function fakeBridge(over: Partial<LayoutBridge> = {}): LayoutBridge & { calls: unknown[][] } {
  const calls: unknown[][] = [];
  const rec =
    <A extends unknown[], R>(name: string, f: (...a: A) => R) =>
    (...a: A): R => {
      calls.push([name, ...a]);
      return f(...a);
    };
  return {
    calls,
    open: rec("open", () => Promise.resolve({ reused: false, top_cell: "spm", run_dir: RUN, lyp: null, lyp_note: "no layer properties", has_markers: true })),
    showDrc: rec("showDrc", () => Promise.resolve(shown)),
    showPath: rec("showPath", () =>
      Promise.resolve({ shown: { ...shown, by: "box" as const }, boxes: [{ instance: "_1_", master: "buf", bbox: [0, 0, 1, 1] as Rect }], missing: ["clk"] }),
    ),
    events: rec("events", () => Promise.resolve({ selections: [], closed: false })),
    status: rec("status", () => Promise.resolve({ open: true, run_dir: RUN, gds: null, has_lyp: false, has_instances: false })),
    cancel: rec("cancel", () => Promise.resolve()),
    close: rec("close", () => Promise.resolve()),
    thumbnail: rec("thumbnail", () => Promise.resolve(new Uint8Array([137, 80, 78, 71]))),
    view: rec("view", () => Promise.resolve(new Uint8Array([137, 80, 78, 71]))),
    ...over,
  };
}

let prev: LayoutBridge;
let prevFlow: FlowBridge;

beforeEach(() => {
  projectStore.set({ info: { name: "t", root: ROOT, top: "top", backends: [] }, tree: [], loading: false, error: null });
  resetLayoutState();
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
  URL.createObjectURL = vi.fn(() => "blob:fake");
  URL.revokeObjectURL = vi.fn();
});

afterEach(() => {
  cleanup();
  clearThumbnails();
  if (prev) setLayoutBridge(prev);
  if (prevFlow) setFlowBridge(prevFlow);
  projectStore.set({ info: null, tree: [], loading: false, error: null });
});

const install = (b: LayoutBridge) => void (prev = setLayoutBridge(b));

describe("api", () => {
  it("showDrcInLayout sends the project, the run, the rule and the box", async () => {
    const b = fakeBridge();
    install(b);
    await showDrcInLayout(RUN, "space.m1", [1, 2, 3, 4]);
    expect(b.calls).toEqual([["showDrc", ROOT, RUN, "space.m1", [1, 2, 3, 4]]]);
    const s = layoutStore.get();
    expect(s.open && !s.busy && s.error === null).toBe(true);
    expect(s.last).toContain("DRC space.m1: marker at 1, 2, 3, 4 um");
  });

  it("a box fallback says why", async () => {
    install(fakeBridge({ showDrc: () => Promise.resolve({ ...shown, by: "box", note: "no KLayout marker database in this run" }) }));
    await showDrcInLayout(null, "m1.1", [0, 0, 1, 1]);
    expect(layoutStore.get().last).toContain("box at 1, 2, 3, 4 um (no KLayout marker database in this run)");
  });

  it("showPathInLayout sends the pins and reports the skipped ones", async () => {
    const b = fakeBridge();
    install(b);
    await showPathInLayout(RUN, ["clk", "_1_/A"]);
    expect(b.calls).toEqual([["showPath", ROOT, RUN, ["clk", "_1_/A"]]]);
    expect(layoutStore.get().last).toBe("Timing path: 1 cells highlighted, 1 pins are ports or unknown");
  });

  it("a failure is shown on the Layout tab, not swallowed", async () => {
    install(fakeBridge({ showPath: () => Promise.reject(new Error("openroad could not list the instances")) }));
    await showPathInLayout(RUN, ["a/b"]);
    expect(layoutStore.get().error).toContain("openroad could not list");
    expect(layoutStore.get().busy).toBe(false);
    expect(tabsStore.get().tabs.some((t) => t.id === "layout")).toBe(true);
  });

  it("needs an open project", async () => {
    projectStore.set({ info: null, tree: [], loading: false, error: null });
    const b = fakeBridge();
    install(b);
    await openRun(null);
    expect(b.calls).toEqual([]);
    expect(layoutStore.get().error).toBe("Open a project first.");
  });

  it("selection events update the page; a cleared selection and a closed window reset it", async () => {
    const pick: Picked = { count: 1, cell: "buf", layer: "67/20", layer_name: null, area: [0, 0, 1, 1], instance: "_1_", master: "buf", source: null };
    const events = vi.fn();
    install(fakeBridge({ events }));
    layoutStore.set((s) => ({ ...s, open: true }));
    events.mockResolvedValueOnce({ selections: [pick], closed: false });
    expect(await pollOnce()).toBe(true);
    expect(layoutStore.get().selection?.instance).toBe("_1_");
    events.mockResolvedValueOnce({ selections: [{ ...pick, count: 0, instance: null }], closed: false });
    await pollOnce();
    expect(layoutStore.get().selection).toBeNull();
    events.mockResolvedValueOnce({ selections: [pick], closed: true });
    expect(await pollOnce()).toBe(false);
    expect(layoutStore.get().open).toBe(false);
  });

  it("parses a netlist source and opens it in the editor", async () => {
    expect(parseSource("/work/rtl/spm.v:61.14-61.19")).toEqual({ path: "rtl/spm.v", line: 61, column: 14 });
    expect(parseSource("nonsense")).toBeNull();
    await openSelectionSource({ count: 1, cell: null, layer: null, layer_name: null, area: null, instance: "u1", master: null, source: "/work/rtl/spm.v:61.14-61.19" });
    expect(openFile).toHaveBeenCalledWith("F:/proj/rtl/spm.v", { line: 61, column: 14 });
  });
});

describe("parse", () => {
  it("reads the shapes Rust sends and rejects others", () => {
    const o = parseOpen({ opened: { reused: true, info: { top_cell: "spm" } }, run_dir: RUN, lyp: null, lyp_note: null, has_markers: false });
    expect(o).toMatchObject({ reused: true, top_cell: "spm", has_markers: false });
    expect(() => parseOpen({ opened: {} })).toThrow(/layout:/);
    expect(parsePath({ shown, boxes: [], missing: ["clk"] }).missing).toEqual(["clk"]);
    expect(() => parsePath({ shown: { ...shown, area: [1, 2, 3] }, boxes: [], missing: [] })).toThrow(/not a box/);
    expect(parsePolled({ selections: [{ count: 0 }], closed: false }).selections[0]!.instance).toBeNull();
  });
});

describe("Layout tab", () => {
  it("opens the latest run, shows notes, and closes", async () => {
    const b = fakeBridge();
    install(b);
    prevFlow = setFlowBridge({ runs: () => Promise.resolve([]) } as unknown as FlowBridge);
    render(<LayoutView />);
    fireEvent.click(screen.getByRole("button", { name: "Open the latest run in KLayout" }));
    await waitFor(() => expect(screen.getByRole("status").textContent).toContain("KLayout is open"));
    expect(screen.getByText("no layer properties.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Close KLayout" }));
    await waitFor(() => expect(screen.getByRole("status").textContent).toContain("not running"));
    expect(b.calls.map((c) => c[0])).toEqual(["open", "close"]);
  });

  it("lists flow runs with thumbnails and opens one", async () => {
    const b = fakeBridge();
    install(b);
    const run = { op: "flow", name: "r1", dir: RUN, status: "ok", started: null, duration_ms: null, summary: "all steps ok", errors: 0, warnings: 0, problem: null };
    prevFlow = setFlowBridge({ runs: () => Promise.resolve([run, { ...run, op: "sim", name: "s1", dir: "x" }]) } as unknown as FlowBridge);
    render(<LayoutView />);
    const img = await screen.findByRole("img", { name: `Layout of ${RUN}` });
    expect(img.getAttribute("src")).toBe("blob:fake");
    expect(screen.queryByText("s1")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Open r1 in KLayout" }));
    await waitFor(() => expect(b.calls.some((c) => c[0] === "open" && c[2] === RUN)).toBe(true));
  });

  it("shows the selected cell and says why there is no source", () => {
    install(fakeBridge());
    prevFlow = setFlowBridge({ runs: () => Promise.resolve([]) } as unknown as FlowBridge);
    layoutStore.set((s) => ({ ...s, open: true, selection: { count: 1, cell: "sky130_fd_sc_hd__buf_6", layer: "67/20", layer_name: "li1.drawing", area: null, instance: "_128_", master: "sky130_fd_sc_hd__buf_6", source: null } }));
    render(<LayoutView />);
    const sel = screen.getByRole("region", { name: "Selection in KLayout" });
    expect(within(sel).getByText("_128_")).toBeTruthy();
    expect(within(sel).getByText(/drops source locations/)).toBeTruthy();
  });
});

describe("signoff hook", () => {
  const fixtures = import.meta.glob("../signoff/fixtures/*.json", { eager: true, import: "default" });

  it("the timing view passes the pins of the chosen path", () => {
    const report = parseReport(fixtures["../signoff/fixtures/report_fail.json"]);
    const sta = report.checks.find((c) => c.kind === "sta" && staPaths(c, "setup").length > 0)!;
    const onPath = vi.fn();
    render(<SignoffReportView report={report} onShowPathInLayout={onPath} />);
    fireEvent.click(within(screen.getByRole("group", { name: "Checks" })).getByRole("button", { name: /^Timing/ }));
    if (sta.scope) fireEvent.change(screen.getByRole("combobox", { name: "Corner" }), { target: { value: sta.scope } });
    fireEvent.click(screen.getByRole("button", { name: "Show path in layout" }));
    expect(onPath).toHaveBeenCalledWith(staPaths(sta, "setup")[0]!.stages.map((s) => s.pin));
  });

  it("the button is disabled until the callback is given", () => {
    const report = parseReport(fixtures["../signoff/fixtures/report_fail.json"]);
    render(<SignoffReportView report={report} />);
    fireEvent.click(within(screen.getByRole("group", { name: "Checks" })).getByRole("button", { name: /^Timing/ }));
    const btn = screen.queryByRole("button", { name: "Show path in layout" }) as HTMLButtonElement | null;
    if (btn) expect(btn.disabled).toBe(true);
  });

  it("has designed states for the run list: reading, empty with one action, error with retry", async () => {
    install(fakeBridge());
    let calls = 0;
    prevFlow = setFlowBridge({
      runs: () => (++calls === 1 ? Promise.reject(new Error("runs dir unreadable")) : Promise.resolve([])),
    } as unknown as FlowBridge);
    render(<LayoutView />);
    expect(screen.getByText("Reading the flow runs...")).toBeTruthy();
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("runs dir unreadable");
    fireEvent.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("No flow runs yet.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Open the flow graph" })).toBeTruthy();
    // The session state is a word and an icon, not a colour.
    expect(screen.getByText("KLayout closed")).toBeTruthy();
  });
});
