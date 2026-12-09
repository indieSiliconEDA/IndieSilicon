// File > User Manual: the desktop app guide and the CLI reference of the docs site (bundled, so it
// works offline), and every command the app has registered, with its menu and shortcut.

import { contributions } from "../../core/registry.ts";
import { MENUS } from "../../shell/menus.ts";
import { Tabs } from "../../ui/index.ts";
import { Markdown } from "../agent/markdown.tsx";
import appGuide from "../../../../site/src/desktop-app.md?raw";
import cliReference from "../../../../site/src/reference/cli.md?raw";

import "../agent/agent.css";
import "./manual.css";

/** Drops HTML comments, and turns in-page links (`[x](#y)`, no anchors in the app) into their text. */
export const forTab = (md: string): string => md.replace(/<!--[\s\S]*?-->\n?/g, "").replace(/\[([^\]]+)\]\(#[^)]*\)/g, "$1");

function AppCommands() {
  const menu = new Map(MENUS.flatMap((m) => m.entries.map((e) => [e.command, { where: `${m.label} > ${e.label}`, keys: e.hint }] as const)));
  const commands = [...contributions.commands()].sort((a, b) => a.title.localeCompare(b.title));
  return (
    <div className="md">
      <p>Every command the app has. Run any of them from the Command Palette (Ctrl+K) by typing its name.</p>
      <div className="md-table-wrap">
        <table className="md-table">
          <thead>
            <tr>
              <th>Command</th>
              <th>Menu</th>
              <th>Shortcut</th>
            </tr>
          </thead>
          <tbody>
            {commands.map((c) => (
              <tr key={c.id}>
                <td>{c.title}</td>
                <td>{menu.get(c.id)?.where ?? ""}</td>
                <td>{menu.get(c.id)?.keys ?? ""}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}

export function ManualTab() {
  return (
    <div className="manual ui-scope">
      <Tabs
        label="User manual"
        tabs={[
          { id: "app", label: "Using the app", panel: <Markdown text={forTab(appGuide)} /> },
          { id: "commands", label: "App commands", panel: <AppCommands /> },
          { id: "cli", label: "Command line (indie)", panel: <Markdown text={forTab(cliReference)} /> },
        ]}
      />
    </div>
  );
}
