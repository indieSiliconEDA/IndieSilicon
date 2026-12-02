// The layout presets of Synthesize, Implement and Analyze: applied once, to a stage that still has its
// built-in layout; a layout the user saved or changed wins.

import { afterEach, describe, expect, it, vi } from "vitest";

import { PRESETS } from "./presets.ts";

async function freshLayout(saved?: object) {
  localStorage.clear();
  if (saved) localStorage.setItem("indie.layout.v2", JSON.stringify(saved));
  vi.resetModules();
  return import("../../../core/layout.ts");
}

afterEach(() => localStorage.clear());

describe("stage presets", () => {
  it("opens each stage with its browser, width and dock the first time", async () => {
    const L = await freshLayout();
    for (const [stage, preset] of Object.entries(PRESETS)) L.registerStagePreset(stage as "synthesize", preset);
    const want = { synthesize: ["synthesis", 280, true], implement: ["flow", 300, true], analyze: ["signoff", 280, false] } as const;
    for (const [stage, [left, width, dock]] of Object.entries(want)) {
      L.setStage(stage as keyof typeof want);
      expect(L.layoutStore.get()).toMatchObject({ leftActivity: left, leftWidth: width, bottomOpen: dock });
    }
  });

  it("applies only once: a later change by the user is not overwritten", async () => {
    const L = await freshLayout();
    L.registerStagePreset("synthesize", PRESETS.synthesize!);
    L.setStage("synthesize");
    L.setSize("leftWidth", 400);
    L.registerStagePreset("synthesize", PRESETS.synthesize!);
    expect(L.layoutStore.get().leftWidth).toBe(400);
  });

  it("never overrides a layout the user saved", async () => {
    const L = await freshLayout({ stage: "design", layouts: { implement: { leftActivity: null, leftWidth: 333 }, analyze: { bottomHeight: 333 } } });
    for (const [stage, preset] of Object.entries(PRESETS)) L.registerStagePreset(stage as "synthesize", preset);
    L.setStage("implement");
    expect(L.layoutStore.get()).toMatchObject({ leftActivity: null, leftWidth: 333, bottomHeight: 240 });
    L.setStage("analyze");
    expect(L.layoutStore.get()).toMatchObject({ leftActivity: null, bottomOpen: true, bottomHeight: 333 });
    L.setStage("synthesize");
    expect(L.layoutStore.get().leftActivity).toBe("synthesis");
  });
});
