// What the menu bar offers. An entry whose command is not registered is not shown, so nothing is faked.

interface Entry {
  command: string;
  label: string;
  /** Shown after the label. */
  hint?: string;
}

export const MENUS: { label: string; entries: Entry[] }[] = [
  {
    label: "File",
    entries: [
      { command: "project.new", label: "New Project" },
      { command: "project.open", label: "Open Project..." },
      { command: "project.openEngine", label: "Open Engine Project..." },
      { command: "editor.save", label: "Save", hint: "Ctrl+S" },
      { command: "editor.saveAll", label: "Save All" },
      { command: "tab.close", label: "Close Tab" },
      { command: "settings.open", label: "Settings" },
      { command: "onboarding.open", label: "Set up IndieSilicon..." },
      { command: "help.manual", label: "User Manual" },
    ],
  },
  {
    label: "Edit",
    entries: [
      { command: "lsp.formatDocument", label: "Format Document" },
      { command: "lsp.toggleFormatOnSave", label: "Toggle Format on Save" },
    ],
  },
  {
    label: "View",
    entries: [
      { command: "home.open", label: "Project Dashboard" },
      { command: "stage.go.design", label: "Stage 1: Design", hint: "Alt+1" },
      { command: "stage.go.verify", label: "Stage 2: Verify", hint: "Alt+2" },
      { command: "stage.go.synthesize", label: "Stage 3: Synthesize", hint: "Alt+3" },
      { command: "stage.go.implement", label: "Stage 4: Implement", hint: "Alt+4" },
      { command: "stage.go.analyze", label: "Stage 5: Analyze", hint: "Alt+5" },
      { command: "view.toggleLeft", label: "Toggle Left Side Bar" },
      { command: "view.toggleBottom", label: "Toggle Bottom Dock" },
      { command: "theme.toggle", label: "Toggle Light/Dark Theme" },
      { command: "theme.dark", label: "Theme: Dark" },
      { command: "theme.light", label: "Theme: Light" },
      { command: "theme.system", label: "Theme: Follow the System" },
      { command: "palette.open", label: "Command Palette...", hint: "Ctrl+K" },
    ],
  },
  {
    label: "Help",
    entries: [
      { command: "help.shortcuts", label: "Keyboard Shortcuts" },
      { command: "help.about", label: "About IndieSilicon Studio" },
    ],
  },
];
