// First-use layouts of the Design and Verify stages (applied by `registerStagePreset`; a layout the user
// already changed is never touched). The AI assistant stays in the right slot, closed: the inspector is
// open in both stages and the editor or viewer keeps the space.

import type { LayoutState } from "../../../core/layout.ts";
import type { Stage } from "../../../core/stages.ts";

export const PRESETS: Partial<Record<Stage, Partial<LayoutState>>> = {
  // Explorer, editor (or the Home dashboard while no file is open), live messages in a short dock.
  design: { leftActivity: "project", leftWidth: 260, rightActivity: null, bottomOpen: true, bottomPanel: "messages", bottomHeight: 180 },
  // Tests browser, waveform in the centre once a run left one, run logs in the dock.
  verify: { leftActivity: "tests", leftWidth: 300, rightActivity: null, bottomOpen: true, bottomPanel: "logs", bottomHeight: 220 },
};
