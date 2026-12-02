// First-use layouts of Synthesize, Implement and Analyze (applied by `registerStagePreset`; a layout the
// user already changed is never touched). Synthesize: the Synthesis browser and a short dock (the schematic
// gets the space). Implement: the Tasks panel, wider for step names. Analyze: the Signoff browser with the
// dock closed (the signoff page is the viewer).

import type { LayoutState } from "../../../core/layout.ts";
import type { Stage } from "../../../core/stages.ts";

export const PRESETS: Partial<Record<Stage, Partial<LayoutState>>> = {
  synthesize: { leftActivity: "synthesis", leftWidth: 280, bottomOpen: true, bottomPanel: "output", bottomHeight: 180 },
  implement: { leftActivity: "flow", leftWidth: 300, bottomOpen: true, bottomPanel: "output", bottomHeight: 200 },
  analyze: { leftActivity: "signoff", leftWidth: 280, bottomOpen: false, bottomHeight: 200 },
};
