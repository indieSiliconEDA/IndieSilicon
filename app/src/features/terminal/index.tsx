// The integrated terminal: a real PTY for the person, rendered with xterm.js in the bottom panel.
//
// The agent has NO access to this feature (see api.ts and src-tauri/src/pty.rs): the terminal is
// an unconstrained human shell, and the agent only ever runs the allowlisted tools.

import "@xterm/xterm/css/xterm.css";

import { registerFeature } from "../../core/registry.ts";
import { ALL_STAGES } from "../../core/stages.ts";
import { inTauri } from "../../ipc/index.ts";
import { TERMINAL_PANEL_ID, handleExit, handleOutput, openNewTerminal, resetSessions, toggleTerminal } from "./api.ts";
import { ptyBridge } from "./bridge.ts";
import { TerminalPanel } from "./TerminalPanel.tsx";
import "./terminal.css";

registerFeature({
  id: "terminal",
  bottomPanels: [{ id: TERMINAL_PANEL_ID, label: "Terminal", order: 20, stages: ALL_STAGES, component: TerminalPanel }],
  commands: [
    { id: "terminal.toggle", title: "Toggle the terminal", run: toggleTerminal },
    { id: "terminal.new", title: "New terminal", run: openNewTerminal },
  ],
  init() {
    if (!inTauri()) return;
    // A reloaded page lost its tabs but not the shells behind them.
    void resetSessions();
    const listening = Promise.all([ptyBridge.onOutput(handleOutput), ptyBridge.onExit(handleExit)]);
    return () => {
      void listening.then((offs) => offs.forEach((off) => off()));
    };
  },
});
