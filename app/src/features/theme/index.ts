import { registerFeature } from "../../core/registry.ts";
import { setThemePref, toggleTheme } from "../../core/theme.ts";
import { ThemeToggle } from "./ThemeToggle.tsx";

registerFeature({
  id: "theme",
  statusItems: [{ id: "theme.toggle", side: "right", order: 90, component: ThemeToggle }],
  commands: [
    { id: "theme.toggle", title: "Toggle light/dark theme", run: toggleTheme },
    { id: "theme.dark", title: "Theme: Dark", run: () => setThemePref("dark") },
    { id: "theme.light", title: "Theme: Light", run: () => setThemePref("light") },
    { id: "theme.system", title: "Theme: Follow the system", run: () => setThemePref("system") },
  ],
});
