import { icons } from "../../ui/index.ts";
import { registerFeature } from "../../core/registry.ts";
import { inTauri } from "../../ipc/index.ts";
import { LAYOUT_TAB_ID, clearThumbnails, openLayoutTab, startPolling } from "./api.ts";
import { LayoutView } from "./LayoutView.tsx";

registerFeature({
  id: "layout",
  activities: [{ id: LAYOUT_TAB_ID, label: "Layout", icon: <icons.Cpu size={22} />, order: 28, stages: ["implement"], run: openLayoutTab }],
  tabViews: [{ kind: "layout", component: () => <LayoutView /> }],
  commands: [{ id: "layout.open", title: "Open the layout page", run: openLayoutTab }],
  init() {
    // Selections made in KLayout reach the page while a session is open (best effort).
    const stop = inTauri() ? startPolling() : undefined;
    return () => {
      stop?.();
      clearThumbnails();
    };
  },
});
