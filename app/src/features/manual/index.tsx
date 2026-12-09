import { registerFeature } from "../../core/registry.ts";
import { openTab } from "../../core/tabs.ts";
import { ManualTab } from "./ManualTab.tsx";

export const MANUAL_TAB = { id: "manual", kind: "manual", title: "User Manual" } as const;

registerFeature({
  id: "manual",
  tabViews: [{ kind: MANUAL_TAB.kind, component: ManualTab }],
  commands: [{ id: "help.manual", title: "User manual", run: () => openTab({ ...MANUAL_TAB }) }],
});
