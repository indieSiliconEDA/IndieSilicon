// TypeScript mirror of `app/src-tauri/src/settings.rs`. `fixtures/settings.json` is written by
// the Rust test and parsed by `settings.test.tsx`, so drift fails a test.

export type ThemeSetting = "system" | "light" | "dark";
export type KeybindingPreset = "vscode" | "none";

export interface Settings {
  version: number;
  theme: ThemeSetting;
  editor_font_family: string;
  editor_font_size: number;
  keybinding_preset: KeybindingPreset;
  /** Empty means automatic. */
  wsl_distro: string;
  docker_image: string;
  tool_path_extras: string[];
  agent_model: string;
}

export interface LoadedSettings {
  settings: Settings;
  /** Invalid fields of the file that were replaced by their defaults. */
  warnings: string[];
  path: string;
}

/** Whether a key is configured, never the key. */
export interface KeyStatus {
  has_key: boolean;
  source: "environment" | "keychain" | null;
  error?: string;
}

export const THEMES: readonly ThemeSetting[] = ["system", "light", "dark"];
export const KEYBINDING_PRESETS: readonly KeybindingPreset[] = ["vscode", "none"];
export const FONT_SIZE_RANGE = { min: 8, max: 40 } as const;

export const DEFAULT_SETTINGS: Settings = {
  version: 1,
  theme: "system",
  editor_font_family: "'Cascadia Code', 'Fira Code', Consolas, monospace",
  editor_font_size: 13,
  keybinding_preset: "vscode",
  wsl_distro: "",
  docker_image: "",
  tool_path_extras: [],
  agent_model: "",
};
