import { registerFeature } from "../../core/registry.ts";
import { ALL_STAGES } from "../../core/stages.ts";
import { openTab } from "../../core/tabs.ts";
import { inTauri } from "../../ipc/index.ts";
import { refreshStatus } from "../agent/api.ts";
import { icons } from "../../ui/index.ts";
import { SettingsView } from "./SettingsView.tsx";
import { startSettings } from "./setup.ts";
import "./settings.css";

export const SETTINGS_TAB_ID = "settings";

function openSettings(): void {
  openTab({ id: SETTINGS_TAB_ID, kind: "settings", title: "Settings" });
}

registerFeature({
  id: "settings",
  activities: [{ id: "settings", label: "Settings", icon: <icons.Settings size={22} />, order: 95, stages: ALL_STAGES, position: "bottom", run: openSettings }],
  tabViews: [{ kind: "settings", component: SettingsView }],
  commands: [{ id: "settings.open", title: "Open Settings", run: openSettings }],
  init() {
    if (!inTauri()) return;
    return startSettings({ keyChanged: () => void refreshStatus() });
  },
});
