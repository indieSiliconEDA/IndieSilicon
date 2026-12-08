import { icons } from "../../ui/index.ts";
import { registerFeature } from "../../core/registry.ts";
import { inTauri } from "../../ipc/index.ts";
import { useFlow } from "../flow/api.ts";
import { LAYOUT_TAB_ID, LAYOUT_VIEW_KIND, clearThumbnails, latestFinishedRun, openLayoutTab, openLayoutViewer, startPolling } from "./api.ts";
import { LayoutView } from "./LayoutView.tsx";
import { LayoutViewer } from "./LayoutViewer.tsx";

registerFeature({
  id: "layout",
  activities: [{ id: LAYOUT_TAB_ID, label: "Layout", icon: <icons.Cpu size={22} />, order: 28, stages: ["implement"], run: openLayoutTab }],
  tabViews: [
    { kind: "layout", component: () => <LayoutView /> },
    { kind: LAYOUT_VIEW_KIND, component: LayoutViewer },
  ],
  toolbar: [
    {
      id: "layout.view",
      label: "Layout",
      title: "Show the chip layout of the newest finished flow run (zoom with a pinch)",
      icon: <icons.Layers size={14} />,
      order: 57,
      stages: ["implement"],
      group: "run",
      useStatus: () => ({ enabled: useFlow((s) => latestFinishedRun(s.history) !== null) }),
      run: () => openLayoutViewer(),
    },
  ],
  commands: [
    { id: "layout.open", title: "Open the layout page", run: openLayoutTab },
    { id: "layout.view", title: "Show the layout of the newest finished flow run", run: () => openLayoutViewer() },
  ],
  init() {
    // Selections made in KLayout reach the page while a session is open (best effort).
    const stop = inTauri() ? startPolling() : undefined;
    return () => {
      stop?.();
      clearThumbnails();
    };
  },
});
