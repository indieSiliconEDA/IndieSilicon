// Workspaces of Synthesize, Implement and Analyze (U3b): the Synthesis browser, the three inspectors
// and the first-visit tab. The Tasks browser and the Signoff browser are the views of the existing
// `flow` and `signoff` activities (their ids were taken); the layout presets are in presets.ts (applied through `registerStagePreset`).

import { registerStagePreset } from "../../../core/layout.ts";
import { registerFeature } from "../../../core/registry.ts";
import type { Stage } from "../../../core/stages.ts";
import { icons } from "../../../ui/index.ts";
import { showDrcInLayout, showPathInLayout } from "../../layout/api.ts";
import { signoffStore } from "../../signoff/api.ts";
import { CheckInspector, StepInspector, SynthesisInspector } from "./inspectors.tsx";
import { SynthesisBrowser } from "./SynthesisBrowser.tsx";
import { PRESETS } from "./presets.ts";
import { watchFirstVisits } from "./visit.ts";

registerFeature({
  id: "synth-impl-analyze",
  activities: [{ id: "synthesis", label: "Synthesis", icon: <icons.Cpu size={22} />, order: 30, stages: ["synthesize"], view: SynthesisBrowser }],
  inspectors: [
    { id: "inspector.synthesis", label: "Schematic selection", stages: ["synthesize"], component: SynthesisInspector },
    { id: "inspector.flow-step", label: "Flow step", stages: ["implement"], component: StepInspector },
    {
      id: "inspector.signoff-check",
      label: "Signoff check",
      stages: ["analyze"],
      // The same layout wiring as the signoff page (signoff/index.tsx, task 8C).
      component: () => (
        <CheckInspector
          onShowInLayout={(rule, box) => void showDrcInLayout(signoffStore.get().report?.run_dir ?? null, rule, box)}
          onShowPathInLayout={(pins) => void showPathInLayout(signoffStore.get().report?.run_dir ?? null, pins)}
        />
      ),
    },
  ],
  init() {
    for (const [stage, preset] of Object.entries(PRESETS) as [Stage, NonNullable<(typeof PRESETS)[Stage]>][]) registerStagePreset(stage, preset);
    return watchFirstVisits();
  },
});
