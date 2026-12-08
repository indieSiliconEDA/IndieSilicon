// The workspaces as the app registers them: the left bar of each stage shows its browser, the
// inspector slot has one contribution per stage, and the first visit of a stage opens its viewer
// once without running anything. (The layout preset itself is tested in core/layout.test.ts.)

import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { layoutStore, setStage } from "../../../core/layout.ts";
import { contributions } from "../../../core/registry.ts";
import { closeTab, tabsStore } from "../../../core/tabs.ts";
import { SideBar } from "../../../shell/ActivityBar.tsx";
import { setFlowBridge } from "../../flow/bridge.ts";
import type { FlowBridge } from "../../flow/bridge.ts";
import { projectStore } from "../../project/api.ts";
import { setSchematicBridge } from "../../schematic/bridge.ts";
import { setSignoffBridge } from "../../signoff/bridge.ts";
import "../../index.ts";
import { VISITED_KEY, openFirstVisit } from "./visit.ts";

// jsdom has no canvas; the terminal panel is never rendered here.
vi.mock("@xterm/xterm", () => ({ Terminal: class {} }));
vi.mock("@xterm/addon-fit", () => ({ FitAddon: class {} }));

const ROOT = "/proj";
const generate = vi.fn(async () => {
  throw new Error("must not run on a first visit");
});
const collect = vi.fn(async () => {
  throw new Error("no reports");
});
const flow: FlowBridge = {
  steps: vi.fn(async () => {
    throw new Error("no engine");
  }),
  run: vi.fn(),
  cancel: vi.fn(),
  runs: vi.fn(async () => []),
  diff: vi.fn(),
  onEvent: vi.fn(async () => () => undefined),
  last: vi.fn(async () => null),
};

beforeEach(() => {
  localStorage.removeItem(VISITED_KEY);
  act(() => setStage("design"));
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
  projectStore.set({ info: null, tree: [], loading: false, error: null });
  setSchematicBridge({ generate, cancel: vi.fn() });
  setSignoffBridge({ collect });
  setFlowBridge(flow);
  generate.mockClear();
});

afterEach(() => {
  cleanup();
  act(() => setStage("design"));
});

describe("registration", () => {
  it("each of the three stages has its browser in the left bar and an inspector", () => {
    const by = (id: string) => contributions.activities().find((a) => a.id === id);
    expect(by("synthesis")).toMatchObject({ stages: ["synthesize"], view: expect.any(Function) });
    expect(by("flow")).toMatchObject({ stages: ["implement"], view: expect.any(Function) });
    expect(by("signoff")).toMatchObject({ stages: ["analyze"], view: expect.any(Function) });
    const inspectors = contributions.inspectors().filter((i) => i.id.startsWith("inspector."));
    expect(inspectors.flatMap((i) => i.stages ?? [])).toEqual(expect.arrayContaining(["synthesize", "implement", "analyze"]));
    expect(inspectors.every((i) => i.stages?.length === 1)).toBe(true);
  });

  it("the first time a stage is shown it opens with its preset: browser, widths and dock", () => {
    const want = { synthesize: ["synthesis", 280, true], implement: ["flow", 300, true], analyze: ["signoff", 280, false] } as const;
    for (const [stage, [left, width, dock]] of Object.entries(want)) {
      act(() => setStage(stage as keyof typeof want));
      expect(layoutStore.get()).toMatchObject({ leftActivity: left, leftWidth: width, bottomOpen: dock });
    }
  });

  it("the side bar of each stage renders its browser", () => {
    for (const [stage, label] of [["synthesize", "Synthesis"], ["implement", "Flow tasks"], ["analyze", "Signoff"]] as const) {
      act(() => setStage(stage));
      const { unmount } = render(<SideBar side="left" />);
      expect(screen.getByRole("complementary", { name: label })).toBeTruthy();
      unmount();
    }
  });
});

describe("first visit of a stage", () => {
  it("opens the stage's viewer once, and runs nothing", () => {
    act(() => projectStore.set({ info: { name: "t", root: ROOT, top: "top", backends: [] }, tree: [], loading: false, error: null }));
    const open = () => tabsStore.get().tabs.map((t) => t.id);

    act(() => setStage("synthesize"));
    expect(open()).toContain("schematic");
    expect(generate).not.toHaveBeenCalled();
    act(() => setStage("implement"));
    expect(open()).toContain("flow");
    act(() => setStage("analyze"));
    expect(open()).toContain("signoff");

    // a tab the user closed stays closed when the stage is shown again
    act(() => closeTab("flow"));
    act(() => setStage("design"));
    act(() => setStage("implement"));
    expect(open()).not.toContain("flow");
    expect(JSON.parse(localStorage.getItem(VISITED_KEY)!)).toEqual(["synthesize", "implement", "analyze"]);
  });

  it("waits for a project: nothing opens without one, and Design and Verify have no first-visit tab", () => {
    act(() => setStage("synthesize"));
    expect(tabsStore.get().tabs.map((t) => t.id)).not.toContain("schematic");
    expect(openFirstVisit("verify")).toBe(false);
    act(() => projectStore.set({ info: { name: "t", root: ROOT, top: "top", backends: [] }, tree: [], loading: false, error: null }));
    expect(tabsStore.get().tabs.map((t) => t.id)).toContain("schematic");
  });
});
