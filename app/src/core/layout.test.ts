import { act } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { layoutStore, loadLayouts, panelId, registerStagePreset, setStage, showActivity, showBottomPanel, stageStore, toggleBottom } from "./layout.ts";
import { registerFeature, resetRegistry } from "./registry.ts";

afterEach(() => act(() => setStage("design")));

describe("layout v2", () => {
  it("showing a side bar view the stage lacks goes to a stage that has it", () => {
    registerFeature({ id: "t", activities: [{ id: "tests", label: "Tests", icon: null, stages: ["verify"] }] });
    act(() => setStage("analyze"));
    act(() => showActivity("left", "tests"));
    expect(stageStore.get()).toBe("verify");
    expect(layoutStore.get().leftActivity).toBe("tests");
    resetRegistry();
  });

  it("starts from defaults, one layout per stage", () => {
    const { stage, layouts } = loadLayouts(null, null);
    expect(stage).toBe("design");
    expect(layouts.design.leftActivity).toBe("project");
    expect(layouts.verify.leftActivity).toBe("tests");
    expect(layouts.synthesize.leftActivity).toBeNull();
  });

  it("migrates v1 into the Design stage and leaves the others at their defaults", () => {
    const v1 = JSON.stringify({ leftActivity: "outline", leftWidth: 333, bottomOpen: false });
    const { stage, layouts } = loadLayouts(v1, null);
    expect(stage).toBe("design");
    expect(layouts.design).toMatchObject({ leftActivity: "outline", leftWidth: 333, bottomOpen: false, bottomHeight: 240 });
    expect(layouts.verify).toMatchObject({ leftActivity: "tests", leftWidth: 260, bottomOpen: true });
  });

  it("prefers v2 over v1 and ignores garbage", () => {
    const v2 = JSON.stringify({ stage: "implement", layouts: { implement: { leftWidth: 400 } } });
    const loaded = loadLayouts(JSON.stringify({ leftWidth: 999 }), v2);
    expect(loaded.stage).toBe("implement");
    expect(loaded.layouts.implement.leftWidth).toBe(400);
    expect(loaded.layouts.design.leftWidth).toBe(260);
    expect(loadLayouts("{nope", "[1]").stage).toBe("design");
    expect(loadLayouts(null, JSON.stringify({ stage: "bogus" })).stage).toBe("design");
  });

  it("restores each stage's layout when switching and saves them under indie.layout.v2", () => {
    act(() => setStage("design"));
    act(() => toggleBottom());
    const designBottom = layoutStore.get().bottomOpen;
    act(() => setStage("verify"));
    expect(stageStore.get()).toBe("verify");
    expect(layoutStore.get().leftActivity).toBe("tests");
    expect(layoutStore.get().bottomOpen).toBe(true);
    act(() => setStage("design"));
    expect(layoutStore.get().bottomOpen).toBe(designBottom);

    const saved = JSON.parse(localStorage.getItem("indie.layout.v2")!);
    expect(saved.stage).toBe("design");
    expect(Object.keys(saved.layouts)).toEqual(["design", "verify", "synthesize", "implement", "analyze"]);
    expect(saved.layouts.design.bottomOpen).toBe(designBottom);
    act(() => toggleBottom()); // put it back
  });

  it("a stage never opens the AI assistant on its own: the right panel stays as the user left it", () => {
    act(() => setStage("analyze"));
    act(() => layoutStore.set((s) => ({ ...s, rightActivity: "agent" }))); // opened once on Analyze
    act(() => setStage("implement"));
    expect(layoutStore.get().rightActivity).toBe("agent");
    act(() => layoutStore.set((s) => ({ ...s, rightActivity: null }))); // closed on Implement
    act(() => setStage("analyze"));
    expect(layoutStore.get().rightActivity).toBeNull();
  });
});

describe("dock tab ids renamed by U4", () => {
  it("maps saved v2 and v1 layouts: output is logs, problems is messages, other ids are kept", () => {
    const v2 = JSON.stringify({
      stage: "verify",
      layouts: { design: { bottomPanel: "problems" }, verify: { bottomPanel: "output" }, implement: { bottomPanel: "terminal" }, analyze: { bottomPanel: "crossprobe" } },
    });
    const { layouts } = loadLayouts(null, v2);
    expect([layouts.design.bottomPanel, layouts.verify.bottomPanel, layouts.implement.bottomPanel, layouts.analyze.bottomPanel]).toEqual(["messages", "logs", "terminal", "crossprobe"]);
    expect(layouts.synthesize.bottomPanel).toBe("logs");
    expect(loadLayouts(JSON.stringify({ bottomPanel: "output" }), null).layouts.design.bottomPanel).toBe("logs");
  });

  it("showBottomPanel and presets accept the old ids", () => {
    showBottomPanel("problems");
    expect(layoutStore.get()).toMatchObject({ bottomPanel: "messages", bottomOpen: true });
    showBottomPanel("output");
    expect(layoutStore.get().bottomPanel).toBe("logs");
    registerStagePreset("analyze", { bottomPanel: "problems", bottomHeight: 200 });
    act(() => setStage("analyze"));
    expect(layoutStore.get()).toMatchObject({ bottomPanel: "messages", bottomHeight: 200 });
    expect(panelId("trace")).toBe("trace");
    expect(panelId(null)).toBeNull();
  });
});
