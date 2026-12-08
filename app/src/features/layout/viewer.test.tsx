// The in-app layout viewer: the Implement "Layout" button is enabled once a flow run finished and
// opens the newest one; the render pans with a two-finger swipe, zooms with a pinch, fits back,
// and hands the run to KLayout.

import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import axe from "axe-core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { setStage } from "../../core/layout.ts";
import { tabsStore } from "../../core/tabs.ts";
import { ActionStrip } from "../../shell/ActionStrip.tsx";
import { flowStore, resetFlow } from "../flow/api.ts";
import type { RunEntry } from "../flow/types.ts";
import { projectStore } from "../project/api.ts";
import { LAYOUT_VIEW_TAB_ID, clearThumbnails, latestFinishedRun, openLayoutViewer, resetLayoutState, viewerStore } from "./api.ts";
import { setLayoutBridge } from "./bridge.ts";
import type { LayoutBridge } from "./bridge.ts";
import "./index.tsx";
import { LayoutViewer } from "./LayoutViewer.tsx";

const ROOT = "F:/proj";
const run = (name: string, status: RunEntry["status"], op = "flow"): RunEntry => ({
  op,
  name,
  dir: `${ROOT}/runs/flow/${name}`,
  status,
  started: null,
  duration_ms: null,
  summary: "",
  errors: 0,
  warnings: 0,
  problem: null,
});

let view: ReturnType<typeof vi.fn>;
let open: ReturnType<typeof vi.fn>;
let prev: LayoutBridge;

beforeEach(() => {
  projectStore.set({ info: { name: "t", root: ROOT, top: "top", backends: [] }, tree: [], loading: false, error: null });
  resetLayoutState();
  resetFlow();
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
  URL.createObjectURL = vi.fn(() => "blob:layout");
  URL.revokeObjectURL = vi.fn();
  view = vi.fn(() => Promise.resolve(new Uint8Array([137, 80, 78, 71])));
  open = vi.fn(() => Promise.resolve({ reused: false, top_cell: "top", run_dir: "x", lyp: null, lyp_note: null, has_markers: false }));
  prev = setLayoutBridge({ view, open } as unknown as LayoutBridge);
});

afterEach(() => {
  cleanup();
  clearThumbnails();
  setLayoutBridge(prev);
  viewerStore.set({ runDir: null });
  act(() => setStage("design"));
  projectStore.set({ info: null, tree: [], loading: false, error: null });
});

/** jsdom does not decode images: give the render its size and fire load. */
function loaded(w = 4096, h = 4096) {
  const img = screen.getByTestId("layout-image") as HTMLImageElement;
  Object.defineProperty(img, "naturalWidth", { value: w });
  Object.defineProperty(img, "naturalHeight", { value: h });
  fireEvent.load(img);
  return img;
}
const scale = (img: HTMLElement) => Number(/scale\(([\d.]+)\)/.exec(img.style.transform)![1]);

describe("the layout viewer", () => {
  it("takes the newest finished flow run (runs come newest first)", () => {
    expect(latestFinishedRun([run("r3", "failed"), run("s1", "ok", "synth"), run("r2", "ok"), run("r1", "ok")])?.name).toBe("r2");
    expect(latestFinishedRun([run("r1", "failed")])).toBeNull();
  });

  it("the Implement button is off until a flow run finished, then opens that run", () => {
    act(() => setStage("implement"));
    render(<ActionStrip />);
    const button = () => screen.getByRole("button", { name: /^Layout/ }) as HTMLButtonElement;
    expect(button().disabled).toBe(true);
    act(() => flowStore.set((s) => ({ ...s, history: [run("r2", "failed"), run("r1", "ok")] })));
    expect(button().disabled).toBe(false);
    fireEvent.click(button());
    expect(viewerStore.get().runDir).toBe(`${ROOT}/runs/flow/r1`);
    expect(tabsStore.get().tabs.some((t) => t.id === LAYOUT_VIEW_TAB_ID)).toBe(true);
  });

  it("renders the run, fits it, pans with a swipe, zooms with a pinch, and Fit brings it back", async () => {
    openLayoutViewer(`${ROOT}/runs/flow/r1`);
    render(<LayoutViewer />);
    expect(screen.getByRole("status").textContent).toMatch(/Rendering/);
    await act(async () => undefined);
    expect(view).toHaveBeenCalledWith(ROOT, `${ROOT}/runs/flow/r1`);
    const img = loaded();
    const fitted = img.style.transform;
    const k = scale(img);
    expect(k).toBeLessThan(1); // a 4096 px render fits the viewport

    const viewport = screen.getByTestId("layout-viewport");
    fireEvent.wheel(viewport, { deltaX: 10, deltaY: 40, clientX: 100, clientY: 100 });
    expect(scale(img)).toBe(k); // a swipe pans
    expect(img.style.transform).not.toBe(fitted);

    for (let i = 0; i < 5; i++) fireEvent.wheel(viewport, { deltaY: -6, ctrlKey: true, clientX: 100, clientY: 100 });
    expect(scale(img) / k).toBeGreaterThan(1.2); // a pinch zooms

    fireEvent.click(screen.getByRole("button", { name: "Fit" }));
    expect(img.style.transform).toBe(fitted);
    fireEvent.click(screen.getByRole("button", { name: "Zoom in" }));
    expect(scale(img)).toBeGreaterThan(k);
  });

  it("hands the run to KLayout, and shows why when the render fails", async () => {
    openLayoutViewer(`${ROOT}/runs/flow/r1`);
    render(<LayoutViewer />);
    await act(async () => undefined);
    await act(async () => fireEvent.click(screen.getByRole("button", { name: /Open in KLayout/ })));
    expect(open).toHaveBeenCalledWith(ROOT, `${ROOT}/runs/flow/r1`);
    cleanup();
    view.mockRejectedValueOnce(new Error("KLayout was not found"));
    openLayoutViewer(`${ROOT}/runs/flow/r9`);
    render(<LayoutViewer />);
    await act(async () => undefined);
    expect(screen.getByRole("alert").textContent).toContain("KLayout was not found");
  });

  it("without a finished run it says so and offers to run the flow; no axe violations", async () => {
    const clean = async (c: HTMLElement) => {
      const res = await axe.run(c, { rules: { "color-contrast": { enabled: false } } });
      expect(res.violations.map((v) => v.id)).toEqual([]);
    };
    viewerStore.set({ runDir: null });
    const { container } = render(<LayoutViewer />);
    expect(screen.getByText("No finished flow run yet")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Run flow" })).toBeTruthy();
    await clean(container);
    cleanup();
    openLayoutViewer(`${ROOT}/runs/flow/r1`);
    const r = render(<LayoutViewer />);
    await act(async () => undefined);
    loaded();
    await clean(r.container);
  });
});
