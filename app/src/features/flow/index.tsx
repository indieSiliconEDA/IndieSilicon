import { registerFeature } from "../../core/registry.ts";
import { inTauri } from "../../ipc/index.ts";
import { useProjectRoot } from "../project/api.ts";
import { onManifestChanged } from "../project/manifestWatch.ts";
import { onRunFinished } from "../runs/api.ts";
import { FLOW_TAB_KIND, cancelFlow, flowStore, loadFlow, openFlow, refreshHistory, runFlow, startFlowEvents } from "./api.ts";
import { FlowTab } from "./FlowTab.tsx";
import { icons } from "../../ui/index.ts";
import { TasksView } from "../workspaces/synth-impl-analyze/TasksPanel.tsx";

registerFeature({
  id: "flow",
  activities: [{ id: "flow", label: "Flow tasks", icon: <icons.Workflow size={22} />, order: 45, stages: ["implement"], view: TasksView }],
  tabViews: [{ kind: FLOW_TAB_KIND, component: FlowTab, keepAlive: true }],
  toolbar: [
    {
      id: "flow.open",
      label: "Flow",
      title: "Show the RTL-to-GDS flow as a graph",
      icon: <icons.Workflow size={14} />,
      order: 55,
      stages: ["implement"],
      group: "run",
      useStatus: () => ({ enabled: useProjectRoot() !== null }),
      run: openFlow,
    },
  ],
  commands: [
    { id: "flow.open", title: "Open the flow graph", run: openFlow },
    { id: "flow.run", title: "Run the whole flow", run: () => runFlow() },
    { id: "flow.cancel", title: "Cancel the flow run", run: () => cancelFlow() },
  ],
  init() {
    // Without Tauri (a plain browser, jsdom) there is no backend to stream from.
    if (!inTauri()) return;
    const offEvents = startFlowEvents();
    // indie.toml changed outside the app ([pdk], flow variables): read the steps again, not during a run.
    const offManifest = onManifestChanged(() => (flowStore.get().run ? undefined : loadFlow()));
    // A flow run made elsewhere (an autopilot step) shows up in the history and on the page.
    const offRuns = onRunFinished((record) => (record.op === "flow" ? void refreshHistory() : undefined));
    return () => {
      offEvents();
      offManifest();
      offRuns();
    };
  },
});
