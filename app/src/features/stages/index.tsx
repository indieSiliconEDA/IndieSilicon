// The stage model's commands (switch stage, toggle bars, palette, help) and the live stage status.
// The shell's menus, shortcuts and palette all reach these through the command registry.

import { openDialog } from "../../core/dialogs.ts";
import { currentStage, setStage, toggleBottom, toggleLeft } from "../../core/layout.ts";
import { contributions, registerFeature } from "../../core/registry.ts";
import { STAGES, inStage } from "../../core/stages.ts";
import { tabsStore } from "../../core/tabs.ts";
import { requestCloseTab } from "../../shell/closeTab.ts";
import { startProjectStatus } from "./api.ts";

registerFeature({
  id: "stages",
  commands: [
    ...STAGES.map((s, i) => ({ id: `stage.go.${s.id}`, title: `Go to stage ${i + 1}: ${s.label}`, run: () => setStage(s.id) })),
    {
      id: "view.toggleLeft",
      title: "Show or hide the left side bar",
      run: () => {
        const stage = currentStage();
        const first = contributions.activities().find((a) => (a.side ?? "left") === "left" && a.view && inStage(a, stage));
        toggleLeft(first?.id ?? null);
      },
    },
    { id: "view.toggleBottom", title: "Show or hide the bottom dock", run: toggleBottom },
    {
      id: "tab.close",
      title: "Close the active tab",
      run: () => {
        const id = tabsStore.get().activeId;
        if (id) requestCloseTab(id);
      },
    },
    { id: "palette.open", title: "Open the command palette", run: () => openDialog("palette") },
    { id: "help.shortcuts", title: "Keyboard shortcuts", run: () => openDialog("shortcuts") },
    { id: "help.about", title: "About IndieSilicon Studio", run: () => openDialog("about") },
  ],
  init: startProjectStatus,
});
