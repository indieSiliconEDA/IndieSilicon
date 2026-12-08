// The PDK dropdown on the Implement stage row: it lists the catalogue with install state, writes
// the choice through core, reads the flow again (so "needs a [pdk] section" goes away), and
// keeps the old PDK when core refuses.

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import axe from "axe-core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { setStage } from "../../core/layout.ts";
import { ActionStrip } from "../../shell/ActionStrip.tsx";
import { flowStore, loadFlow, resetFlow } from "../flow/api.ts";
import { setFlowBridge } from "../flow/bridge.ts";
import type { FlowBridge } from "../flow/bridge.ts";
import type { FlowInfo } from "../flow/types.ts";
import { parsePdks } from "../onboarding/model.ts";
import { projectStore } from "../project/api.ts";
import { setPdkBridge } from "./bridge.ts";
import type { PdkBridge } from "./bridge.ts";
import "../flow-config";
import "../flow";
import "./index.tsx";
import { PdkPicker } from "./PdkPicker.tsx";

const ROOT = "/proj";
const PDKS = parsePdks([
  { name: "sky130A", title: "SkyWater 130", node: "130 nm", class_label: "Fab", size_gb: 2.5, installed: true },
  { name: "gf180mcuD", title: "GF 180", node: "180 nm", class_label: "Fab", size_gb: 3, installed: true },
  { name: "icsprout55", title: "ICsprout 55", node: "55 nm", class_label: "Fab (experimental)", size_gb: 4, installed: false },
  { name: "asap7", title: "ASAP7", node: "7 nm", class_label: "Learning", size_gb: 1, installed: null },
]);

const info = (pdk: string | null): FlowInfo => ({
  flow: "librelane",
  pdk,
  pdk_class: pdk ? "Fab" : null,
  banner: null,
  manufacturable: pdk !== null,
  steps: [],
  note: pdk ? null : 'indie.toml needs a [pdk] section (name = "sky130A") to run the flow',
});

let onDisk: string | null;
let pdkBridge: { list: ReturnType<typeof vi.fn>; use: ReturnType<typeof vi.fn> };
let flowBridge: FlowBridge;

beforeEach(async () => {
  onDisk = null;
  pdkBridge = {
    list: vi.fn(async () => PDKS),
    use: vi.fn(async (_root: string, name: string) => {
      onDisk = name;
      return name;
    }),
  };
  setPdkBridge(pdkBridge as unknown as PdkBridge);
  flowBridge = {
    steps: vi.fn(async () => info(onDisk)),
    run: vi.fn(),
    cancel: vi.fn(async () => true),
    runs: vi.fn(async () => []),
    diff: vi.fn(),
    onEvent: vi.fn(async () => () => undefined),
  } as unknown as FlowBridge;
  setFlowBridge(flowBridge);
  projectStore.set({ info: { name: "t", root: ROOT, top: "top", backends: [] }, tree: [], loading: false, error: null });
  resetFlow();
  await act(async () => loadFlow());
});

afterEach(() => {
  cleanup();
  projectStore.set({ info: null, tree: [], loading: false, error: null });
});

const picker = () => screen.getByLabelText("PDK") as HTMLSelectElement;
const labels = () => Array.from(picker().options).map((o) => o.textContent);

describe("the PDK dropdown", () => {
  it("lists every PDK with its node, class and install state, and asks for one when none is set", async () => {
    render(<PdkPicker />);
    await waitFor(() => expect(picker().disabled).toBe(false));
    expect(picker().value).toBe("");
    expect(labels()).toEqual(["Choose a PDK", "sky130A · 130 nm", "gf180mcuD · 180 nm", "icsprout55 · 55 nm · Fab (experimental) · not installed", "asap7 · 7 nm · Learning"]);
    expect(pdkBridge.list).toHaveBeenCalledWith(ROOT);
    // Learning PDKs never get manufacturing words (CLAUDE.md rule 5).
    expect(labels().join(" ")).not.toMatch(/tapeout|manufactur/i);
  });

  it("choosing one writes it through core and reads the flow again, so the missing-[pdk] note goes away", async () => {
    render(<PdkPicker />);
    await waitFor(() => expect(picker().disabled).toBe(false));
    expect(flowStore.get().info?.note).toMatch(/needs a \[pdk\] section/);
    await act(async () => fireEvent.change(picker(), { target: { value: "gf180mcuD" } }));
    expect(pdkBridge.use).toHaveBeenCalledWith(ROOT, "gf180mcuD");
    expect(flowStore.get().info?.pdk).toBe("gf180mcuD");
    expect(flowStore.get().info?.note).toBeNull();
    expect(picker().value).toBe("gf180mcuD");
    expect(labels()).not.toContain("Choose a PDK");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("a PDK that is not installed is set, with a pointer to the setup wizard", async () => {
    render(<PdkPicker />);
    await waitFor(() => expect(picker().disabled).toBe(false));
    await act(async () => fireEvent.change(picker(), { target: { value: "icsprout55" } }));
    expect(screen.getByRole("status").textContent).toMatch(/icsprout55 is not installed yet.*Set up IndieSilicon/);
  });

  it("when core refuses, the old PDK stays and the reason is shown", async () => {
    onDisk = "sky130A";
    await act(async () => loadFlow());
    pdkBridge.use.mockRejectedValueOnce(new Error("indie.toml: [pdk] in indie.toml is not a table"));
    render(<PdkPicker />);
    await waitFor(() => expect(picker().disabled).toBe(false));
    expect(picker().value).toBe("sky130A");
    await act(async () => fireEvent.change(picker(), { target: { value: "gf180mcuD" } }));
    expect(screen.getByRole("alert").textContent).toMatch(/not changed: .*not a table/);
    expect(picker().value).toBe("sky130A");
  });

  it("the list cannot be read: the reason shows and the current PDK stays visible", async () => {
    onDisk = "sky130A";
    await act(async () => loadFlow());
    pdkBridge.list.mockRejectedValueOnce(new Error("no Linux backend"));
    render(<PdkPicker />);
    await waitFor(() => expect(screen.getByRole("alert").textContent).toMatch(/no Linux backend/));
    expect(picker().value).toBe("sky130A");
    expect(labels()).not.toContain("Loading...");
  });

  it("is not shown without a project", () => {
    projectStore.set({ info: null, tree: [], loading: false, error: null });
    render(<PdkPicker />);
    expect(screen.queryByLabelText("PDK")).toBeNull();
  });

  it("sits last on the Implement stage row (top right), and only there", async () => {
    act(() => setStage("implement"));
    render(<ActionStrip />);
    const strip = screen.getByRole("toolbar", { name: "Stage actions" });
    await waitFor(() => expect(picker().disabled).toBe(false));
    const items = strip.querySelectorAll(".actionstrip__item");
    expect(within(items[items.length - 1] as HTMLElement).getByLabelText("PDK")).toBeTruthy();
    expect(within(strip).getByRole("button", { name: "Flow config" })).toBeTruthy();
    const r = await axe.run(strip, { rules: { "color-contrast": { enabled: false } } });
    expect(r.violations.map((v) => v.id)).toEqual([]);
    act(() => setStage("synthesize"));
    expect(screen.queryByLabelText("PDK")).toBeNull();
    act(() => setStage("design"));
  });
});
