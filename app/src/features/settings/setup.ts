// Start-up wiring of the settings feature, kept out of `index.tsx` so it can be tested.

import { isRunning } from "../runs/api.ts";
import { getProjectRoot, openProjectDir } from "../project/api.ts";
import { applyAppearance, followThemeToggle, installKeybindings } from "./appearance.ts";
import { backendSettingsChanged, getSettings, loadSettings, onKeyChanged, onSettingsApplied, saveSettings } from "./api.ts";

export interface SetupHooks {
  /** Called after the AI key was set or cleared (the AI panel re-checks its status). */
  keyChanged: () => void;
}

/**
 * Loads the settings, applies them, and keeps the app in step with later changes:
 * - appearance (theme, fonts) is applied on every load and save;
 * - a changed WSL distro, Docker image or tool directory re-opens the current project (unless
 *   a run is in progress), because a project's toolchain is detected when it is opened;
 * - toggling the theme from the status bar is saved as the new theme;
 * - the shortcut preset drives window-level key bindings.
 * Returns the cleanup.
 */
export function startSettings(hooks: SetupHooks): () => void {
  const offs: Array<() => void> = [];
  offs.push(
    onSettingsApplied((prev, next) => {
      applyAppearance(next);
      const root = getProjectRoot();
      if (backendSettingsChanged(prev, next) && root && !isRunning()) void openProjectDir(root);
    }),
  );
  offs.push(onKeyChanged(hooks.keyChanged));
  offs.push(installKeybindings(() => getSettings().keybinding_preset));
  void loadSettings().then(() => {
    // Only after the first load, so the initial theme is not written back to disk.
    offs.push(followThemeToggle(() => getSettings().theme, (theme) => void saveSettings({ ...getSettings(), theme })));
  });
  return () => {
    for (const off of offs.splice(0)) off();
  };
}
