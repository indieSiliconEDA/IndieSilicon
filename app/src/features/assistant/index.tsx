// The assistant screens (Track Q, task Q4): which model answers and how to set one up, the guided download,
// the guide's citations and the autopilot panel. All thin clients of core through `bridge.ts` (hard rule 3).
// The AI panel itself (features/agent) shows the model line and the "Sources used" items.

import { registerFeature } from "../../core/registry.ts";
import { inTauri } from "../../ipc/index.ts";
import { icons } from "../../ui/index.ts";
import { projectStore } from "../project/api.ts";
import { onManifestChanged } from "../project/manifestWatch.ts";
import "./assistant.css";
import { AUTOPILOT_TAB_KIND, MONITOR_ACTIVITY, autostartModel, handleAutopilot, handlePull, openAutopilot, openModelManager, openMonitor, refreshModel, watchModel } from "./api.ts";
import { AutopilotPanel } from "./AutopilotPanel.tsx";
import { MonitorTab } from "./Monitor.tsx";
import { assistantBridge } from "./bridge.ts";
import { AssistantStatus } from "./StatusItem.tsx";

registerFeature({
  id: "assistant",
  activities: [
    { id: "autopilot", label: "Autopilot", icon: <icons.Sparkles size={22} />, order: 13, stages: ["design"], run: openAutopilot, tab: "autopilot" },
    { id: MONITOR_ACTIVITY, label: "Autopilot monitor", icon: <icons.Monitor size={22} />, side: "right", order: 11, stages: ["design"], view: MonitorTab },
  ],
  statusItems: [{ id: "assistant.model", side: "right", order: 10, component: AssistantStatus }],
  tabViews: [{ kind: AUTOPILOT_TAB_KIND, component: AutopilotPanel }],
  commands: [
    { id: "assistant.models", title: "Assistant: choose or set up the model", run: openModelManager },
    { id: "assistant.autopilot", title: "Autopilot: build a design", run: openAutopilot },
    { id: "assistant.monitor", title: "Autopilot: watch the model work (monitor)", run: openMonitor },
  ],
  init() {
    if (!inTauri()) return;
    const pull = assistantBridge.onPull(handlePull);
    const auto = assistantBridge.onAutopilot(handleAutopilot);
    let root = projectStore.get().info?.root ?? null;
    // The model choice lives in the project's indie.toml, so another project may answer with another model.
    const off = projectStore.subscribe(() => {
      const next = projectStore.get().info?.root ?? null;
      if (next === root) return;
      root = next;
      void refreshModel();
    });
    void refreshModel().then(autostartModel);
    const unwatch = watchModel();
    // `indie model use` in the terminal (or a hand edit) changed [agent]: show the model that answers now.
    const offManifest = onManifestChanged(() => refreshModel(true));
    return () => {
      offManifest();
      unwatch();
      off();
      void pull.then((u) => u());
      void auto.then((u) => u());
    };
  },
});
