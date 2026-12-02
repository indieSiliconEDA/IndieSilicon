import { registerFeature } from "../../core/registry.ts";
import { useProjectRoot } from "../project/api.ts";
import { CONFIG_TAB_KIND, openFlowConfig } from "./api.ts";
import { FlowConfigTab } from "./FlowConfigTab.tsx";

registerFeature({
  id: "flow-config",
  tabViews: [{ kind: CONFIG_TAB_KIND, component: FlowConfigTab }],
  toolbar: [
    {
      id: "flow-config.open",
      label: "Flow config",
      title: "Edit the flow settings in indie.toml",
      order: 56,
      stages: ["implement"],
      group: "run",
      useStatus: () => ({ enabled: useProjectRoot() !== null }),
      run: openFlowConfig,
    },
  ],
  commands: [{ id: "flow-config.open", title: "Edit the flow config", run: openFlowConfig }],
});
