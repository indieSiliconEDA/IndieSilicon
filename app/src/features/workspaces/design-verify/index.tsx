// Purpose-built workspaces for the Design and Verify stages (Track U, U3a): a first-use layout per stage,
// the Verify tasks browser, the two inspectors, and what the centre shows when a stage is entered.
// The browsers, editor and viewers are the existing features; this one only arranges them.

import { currentStage, registerStagePreset, stageStore } from "../../../core/layout.ts";
import { registerFeature } from "../../../core/registry.ts";
import { activateTab, tabsStore } from "../../../core/tabs.ts";
import type { Stage } from "../../../core/stages.ts";
import { icons } from "../../../ui/index.ts";
import { openHome } from "../../home/api.ts";
import { runsStore } from "../../runs/api.ts";
import { testsStore } from "../../tests/api.ts";
import { WAVEFORM_TAB_KIND, openWaveform, waveformActionFor } from "../../waveform/api.ts";
import { DesignInspector, VerifyInspector } from "./Inspectors.tsx";
import { PRESETS } from "./presets.ts";
import { VerifyTasks } from "./VerifyTasks.tsx";

const visited = new Set<Stage>();

/**
 * Design shows the editor, or the Home dashboard while no file is open. Verify shows an open waveform; the first
 * time it is entered in a session it also opens the waveform the last run produced (later it never reopens a
 * viewer the user closed).
 */
export function enterStage(stage: Stage): void {
  const first = !visited.has(stage);
  visited.add(stage);
  const { tabs, activeId } = tabsStore.get();
  const active = tabs.find((t) => t.id === activeId);
  if (stage === "design") {
    if (active?.kind === "file" || active?.kind === "home") return;
    const file = tabs.findLast((t) => t.kind === "file");
    if (file) activateTab(file.id);
    else openHome();
  } else if (stage === "verify") {
    if (active?.kind === WAVEFORM_TAB_KIND) return;
    const open = tabs.findLast((t) => t.kind === WAVEFORM_TAB_KIND);
    if (open) return activateTab(open.id);
    const produced = testsStore.get().lastWaves?.path ?? waveformActionFor(runsStore.get().latest["sim"])?.path;
    if (first && produced) openWaveform(produced);
  }
}

registerFeature({
  id: "workspaces-design-verify",
  activities: [{ id: "verify-tasks", label: "Verify tasks", icon: <icons.ListChecks size={22} />, order: 24, stages: ["verify"], view: VerifyTasks }],
  inspectors: [
    { id: "design.inspector", label: "File details", order: 10, stages: ["design"], component: DesignInspector },
    { id: "verify.inspector", label: "Selection details", order: 10, stages: ["verify"], component: VerifyInspector },
  ],
  init() {
    for (const [stage, preset] of Object.entries(PRESETS) as [Stage, NonNullable<(typeof PRESETS)[Stage]>][]) registerStagePreset(stage, preset);
    enterStage(currentStage());
    let last = stageStore.get();
    return stageStore.subscribe(() => {
      const next = stageStore.get();
      if (next !== last) enterStage(next);
      last = next;
    });
  },
});
