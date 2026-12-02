import { toggleTheme, useTheme } from "../../core/theme.ts";
import { icons } from "../../ui/index.ts";
import { StatusButton } from "../panel/StatusButton.tsx";

export function ThemeToggle() {
  const theme = useTheme();
  const Icon = theme === "dark" ? icons.Moon : icons.Sun;
  return (
    <StatusButton icon={<Icon size={12} aria-hidden="true" />} onClick={toggleTheme} title="Switch between light and dark theme" aria-label="Toggle theme">
      {theme === "dark" ? "Dark" : "Light"}
    </StatusButton>
  );
}
