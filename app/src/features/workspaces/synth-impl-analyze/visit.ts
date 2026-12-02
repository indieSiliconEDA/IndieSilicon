// First visit of a stage: the viewer that stage is built around opens once, as a tab. Nothing runs:
// the schematic tab opens empty (its own Refresh builds it), the flow tab only reads the steps,
// the signoff page only reads the reports. A stage already visited never reopens its tab, so a tab
// the user closed stays closed. The layout part of the preset is in presets.ts.

import { currentStage, stageStore } from "../../../core/layout.ts";
import { runCommand } from "../../../core/registry.ts";
import type { Stage } from "../../../core/stages.ts";
import { safeStorage } from "../../../core/store.ts";
import { openTab } from "../../../core/tabs.ts";
import { openFlow } from "../../flow/api.ts";
import { getProjectRoot, projectStore } from "../../project/api.ts";
import { SCHEMATIC_TAB_ID, SCHEMATIC_TAB_KIND } from "../../schematic/api.ts";

export const VISITED_KEY = "indie.stage-visited.v1";

const OPEN: Partial<Record<Stage, () => void>> = {
  synthesize: () => openTab({ id: SCHEMATIC_TAB_ID, kind: SCHEMATIC_TAB_KIND, title: "Schematic" }),
  implement: openFlow,
  analyze: () => void runCommand("signoff.open"),
};

function visited(): Stage[] {
  try {
    const v: unknown = JSON.parse(safeStorage.get(VISITED_KEY) ?? "[]");
    return Array.isArray(v) ? (v as Stage[]) : [];
  } catch {
    return [];
  }
}

/** Opens the stage's viewer the first time the stage is shown with a project open. Returns true when it did. */
export function openFirstVisit(stage: Stage = currentStage()): boolean {
  const open = OPEN[stage];
  const seen = visited();
  if (!open || seen.includes(stage) || !getProjectRoot()) return false;
  safeStorage.set(VISITED_KEY, JSON.stringify([...seen, stage]));
  open();
  return true;
}

/** Runs `openFirstVisit` when the stage changes and when a project opens. Returns the unsubscribe. */
export function watchFirstVisits(): () => void {
  openFirstVisit();
  const offStage = stageStore.subscribe(() => openFirstVisit());
  let root = getProjectRoot();
  const offProject = projectStore.subscribe(() => {
    const next = getProjectRoot();
    if (next !== root) {
      root = next;
      openFirstVisit();
    }
  });
  return () => {
    offStage();
    offProject();
  };
}
