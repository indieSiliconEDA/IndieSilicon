// "Nothing lost": every activity, dock panel and toolbar action the app registers says which
// stages it belongs to. Loads the real feature list (docs/status/U1b-stage-shell.md has the table).

import { describe, expect, it, vi } from "vitest";

import { contributions } from "../../core/registry.ts";
import { STAGES } from "../../core/stages.ts";
import { MENUS } from "../../shell/menus.ts";
import "../index.ts";

// jsdom has no canvas; the terminal panel is never rendered here.
vi.mock("@xterm/xterm", () => ({ Terminal: class {} }));
vi.mock("@xterm/addon-fit", () => ({ FitAddon: class {} }));

const ids = STAGES.map((s) => s.id) as string[];

describe("stage mapping", () => {
  it("every activity, bottom panel and toolbar action names its stages", () => {
    const all = [
      ...contributions.activities().map((c) => ({ slot: "activity", ...c })),
      ...contributions.bottomPanels().map((c) => ({ slot: "bottom panel", ...c })),
      ...contributions.toolbar().map((c) => ({ slot: "toolbar", ...c })),
    ];
    expect(all.length).toBeGreaterThan(15);
    const unmapped = all.filter((c) => !c.stages || c.stages.length === 0 || c.stages.some((s) => !ids.includes(s))).map((c) => `${c.slot} ${c.id}`);
    expect(unmapped).toEqual([]);
  });

  it("every stage keeps at least one dock panel, and Cancel is reachable from every stage", () => {
    for (const s of STAGES) {
      expect(contributions.bottomPanels().some((p) => p.stages?.includes(s.id))).toBe(true);
      expect(contributions.toolbar().find((a) => a.id === "run.cancel")?.stages).toContain(s.id);
    }
  });

  it("the dock is Runs | Logs | Messages | Terminal | Trace, with no Output or Problems panel left", () => {
    expect(contributions.bottomPanels().map((p) => p.id)).toEqual(["runs", "logs", "messages", "terminal", "crossprobe"]);
    expect(contributions.bottomPanels().map((p) => p.label)).toEqual(["Runs", "Logs", "Messages", "Terminal", "Trace"]);
  });

  it("the status bar has the error and warning counts next to the last run", () => {
    expect(contributions.statusItems().map((i) => i.id)).toEqual(expect.arrayContaining(["problems.counts", "runs.last"]));
  });

  it("every menu item has a command", () => {
    const registered = new Set(contributions.commands().map((c) => c.id));
    const missing = MENUS.flatMap((m) => m.entries.map((e) => e.command)).filter((id) => !registered.has(id));
    expect(missing).toEqual([]);
  });
});
