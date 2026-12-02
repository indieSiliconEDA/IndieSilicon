// Applies the appearance settings to the app: theme, editor font (CSS variables and every
// Monaco editor, present and future), and the keyboard shortcut preset.

import { runCommand } from "../../core/registry.ts";
import { setThemePref, themePrefStore } from "../../core/theme.ts";
import type { KeybindingPreset, Settings, ThemeSetting } from "./types.ts";

export function applyAppearance(s: Settings): void {
  setThemePref(s.theme);
  const root = document.documentElement.style;
  root.setProperty("--editor-font-family", s.editor_font_family);
  root.setProperty("--editor-font-size", `${s.editor_font_size}px`);
  void applyToMonaco(s);
}

/** Monaco is heavy and cannot run in jsdom, so it is loaded lazily and failures are ignored. */
let monacoHooked = false;
async function applyToMonaco(s: Settings): Promise<void> {
  try {
    const monaco = await import("monaco-editor/editor/editor.api");
    const options = { fontFamily: s.editor_font_family, fontSize: s.editor_font_size };
    for (const editor of monaco.editor.getEditors()) editor.updateOptions(options);
    if (!monacoHooked) {
      monacoHooked = true;
      // Editors opened later (new tabs) pick up the current settings, not their defaults.
      monaco.editor.onDidCreateEditor((editor) => editor.updateOptions(currentEditorOptions()));
    }
    latest = options;
  } catch {
    /* no Monaco (tests, or it failed to load): the CSS variables still apply */
  }
}

let latest: { fontFamily: string; fontSize: number } | null = null;
function currentEditorOptions(): { fontFamily: string; fontSize: number } {
  return latest ?? { fontFamily: "monospace", fontSize: 13 };
}

/** When the theme is chosen elsewhere (status bar, command palette), the settings follow. Returns the unsubscribe. */
export function followThemeToggle(getTheme: () => ThemeSetting, save: (theme: ThemeSetting) => void): () => void {
  return themePrefStore.subscribe(() => {
    const now = themePrefStore.get();
    if (getTheme() !== now) save(now);
  });
}

// ---- keyboard shortcuts ----------------------------------------------------------------------

export interface Binding {
  /** `KeyboardEvent.key`, lower-case. */
  key: string;
  ctrl: boolean;
  shift: boolean;
  command: string;
  label: string;
}

/** App-level shortcuts per preset. The editor keeps Monaco's own VS Code bindings in every preset. */
export const PRESETS: Record<KeybindingPreset, Binding[]> = {
  vscode: [
    { key: "`", ctrl: true, shift: false, command: "terminal.toggle", label: "Ctrl+` toggles the terminal" },
    { key: "`", ctrl: true, shift: true, command: "terminal.new", label: "Ctrl+Shift+` opens a new terminal" },
    { key: ",", ctrl: true, shift: false, command: "settings.open", label: "Ctrl+, opens settings" },
  ],
  none: [],
};

/** The command a key press runs under `preset`, or null. Cmd counts as Ctrl on macOS. */
export function commandFor(preset: KeybindingPreset, e: Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "shiftKey" | "altKey">): string | null {
  if (e.altKey) return null;
  const ctrl = e.ctrlKey || e.metaKey;
  const key = e.key === "~" ? "`" : e.key.toLowerCase();
  const hit = PRESETS[preset].find((b) => b.key === key && b.ctrl === ctrl && b.shift === e.shiftKey);
  return hit?.command ?? null;
}

/** Listens on the window and runs the preset's commands. Returns the unsubscribe. */
export function installKeybindings(getPreset: () => KeybindingPreset): () => void {
  const onKey = (e: KeyboardEvent) => {
    const command = commandFor(getPreset(), e);
    if (!command) return;
    e.preventDefault();
    try {
      void runCommand(command);
    } catch {
      /* the feature that owns the command is not registered */
    }
  };
  window.addEventListener("keydown", onKey);
  return () => window.removeEventListener("keydown", onKey);
}
