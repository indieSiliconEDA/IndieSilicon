import { registerFeature } from "../../core/registry.ts";
import { icons } from "../../ui/index.ts";
import "./home.css";
import { HOME_TAB, openHome, startHome } from "./api.ts";
import { HomeTab } from "./HomeTab.tsx";

registerFeature({
  id: "home",
  tabViews: [{ kind: HOME_TAB.kind, component: HomeTab }],
  activities: [{ id: "home", label: "Project dashboard", icon: <icons.LayoutDashboard size={22} />, order: 5, stages: ["design"], run: openHome, tab: HOME_TAB.id }],
  commands: [{ id: "home.open", title: "Project dashboard", run: openHome }],
  init: startHome,
});
