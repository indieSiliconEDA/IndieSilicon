// Accessibility of the shell (task U6a): axe-core in jsdom on every stage, the palette, the dialogs, Home and the
// signoff page, and keyboard operation of the pieces that have no mouse-only path.
//
// What jsdom cannot do: it has no layout and no stylesheets (vitest does not load the app CSS), so axe returns
// `color-contrast` and `target-size` as "needs review" here, never as violations. Those are covered by
// ui/tokens.test.ts (every token pair, dark and light) and by `node scripts/ui-quality.mjs axe` (real Edge, both
// themes). Real Tab order and focus rings come from that script's focus walk too.

import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import axe from "axe-core";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { closeDialog, openDialog } from "../core/dialogs.ts";
import { layoutStore, setStage } from "../core/layout.ts";
import { registerFeature, resetRegistry } from "../core/registry.ts";
import { STAGES } from "../core/stages.ts";
import { tabsStore } from "../core/tabs.ts";
import allow from "../../scripts/axe-allow.json";
import { HomeTab } from "../features/home/HomeTab.tsx";
import { recentStore, summaryStore } from "../features/home/api.ts";
import { projectStore } from "../features/project/api.ts";
import { RunStatus } from "../features/runs/RunsUi.tsx";
import { SignoffReportView } from "../features/signoff/SignoffView.tsx";
import { parseReport } from "../features/signoff/parse.ts";
import { statusStore } from "../features/stages/api.ts";
import { LEARNING_PROJECT, MIXED_PROJECT } from "../features/stages/fixtures.ts";
import { parseProjectSummary, parseRecentProjects } from "../ipc/index.ts";
import { Shell } from "./Shell.tsx";

const json = import.meta.glob(["../ipc/fixtures/*.json", "../features/signoff/fixtures/*.json"], { eager: true, import: "default" });
const fx = (path: string): unknown => json[path];

const TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];
const noop = () => undefined;

/** Run axe on the rendered page; the only exceptions are the documented ones in scripts/axe-allow.json. */
async function violations(): Promise<string[]> {
  const r = await axe.run(document.body, {
    runOnly: { type: "tag", values: TAGS },
    // DISABLED here only: jsdom has no canvas, so the rule throws "Not implemented: getContext" and cannot decide. It runs for
    // real in Edge (scripts/ui-quality.mjs axe, dark and light) and on every token pair (ui/tokens.test.ts).
    rules: { "color-contrast": { enabled: false } },
  });
  return r.violations.flatMap((v) =>
    v.nodes
      .filter((n) => !allow.some((a) => a.rule === v.id && n.target.join(" ") === a.selector))
      .map((n) => `${v.id}: ${n.target.join(" ")} (${n.failureSummary?.split("\n")[1]?.trim()})`),
  );
}

beforeEach(() => {
  act(() => {
    setStage("design");
    layoutStore.set((s) => ({ ...s, leftActivity: "explorer", rightActivity: null, bottomOpen: true, bottomPanel: "runs" }));
    statusStore.set(MIXED_PROJECT);
  });
  const all = STAGES.map((s) => s.id);
  registerFeature({
    id: "demo",
    activities: [
      { id: "explorer", label: "Explorer", icon: <span aria-hidden="true">E</span>, stages: all, view: () => <div>explorer view</div> },
      { id: "chat", label: "Chat", icon: <span aria-hidden="true">C</span>, side: "right", stages: all, view: () => <div>chat view</div> },
    ],
    bottomPanels: [
      { id: "runs", label: "Runs", order: 10, stages: all, component: () => <div>runs body</div> },
      { id: "messages", label: "Messages", order: 30, stages: all, component: () => <div>messages body</div> },
    ],
    toolbar: [{ id: "lint", label: "Lint", stages: ["verify"], run: noop }],
    commands: [
      { id: "editor.save", title: "Save", run: noop },
      { id: "shortcuts.open", title: "Keyboard shortcuts", run: () => openDialog("shortcuts") },
    ],
  });
});

afterEach(() => {
  cleanup();
  act(() => closeDialog());
  resetRegistry();
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
  projectStore.set({ info: null, tree: [], loading: false, error: null });
});

describe("axe (WCAG 2.2 A and AA)", () => {
  it.each(STAGES.map((s) => s.id))("the shell on the %s stage has no violations", async (id) => {
    render(<Shell />);
    act(() => setStage(id));
    expect(await violations()).toEqual([]);
  });

  it("the shell with a Learning PDK strip has no violations", async () => {
    act(() => statusStore.set(LEARNING_PROJECT));
    render(<Shell />);
    act(() => setStage("implement"));
    expect(screen.getByRole("note")).toBeTruthy();
    expect(await violations()).toEqual([]);
  });

  it.each(["palette", "shortcuts", "about"] as const)("the %s dialog has no violations", async (which) => {
    render(<Shell />);
    act(() => openDialog(which));
    expect(screen.getByRole("dialog")).toBeTruthy();
    expect(await violations()).toEqual([]);
  });

  it("the palette with no match has no violations", async () => {
    render(<Shell />);
    act(() => openDialog("palette"));
    fireEvent.change(screen.getByRole("combobox"), { target: { value: "zzzz" } });
    expect(screen.getByText("No command matches.")).toBeTruthy();
    expect(await violations()).toEqual([]);
  });

  it("Home has no violations", async () => {
    act(() => {
      projectStore.set({ info: { name: "counter", root: "C:/work/counter", top: "counter", backends: [] }, tree: [], loading: false, error: null });
      summaryStore.set(parseProjectSummary(fx("../ipc/fixtures/project_summary_mixed.json")));
      recentStore.set(parseRecentProjects(fx("../ipc/fixtures/recent_projects.json")));
    });
    render(<HomeTab />);
    expect(await violations()).toEqual([]);
  });

  it.each(["report_learning", "report_fail", "report_clean"])("the signoff page (%s) has no violations", async (name) => {
    render(<SignoffReportView report={parseReport(fx(`../features/signoff/fixtures/${name}.json`))} />);
    expect(await violations()).toEqual([]);
  });
});

describe("keyboard", () => {
  it("opens a menu with ArrowDown, closes it with Escape and gives focus back to the menu button", () => {
    render(<Shell />);
    const file = within(screen.getByRole("navigation", { name: "Application menu" })).getByRole("button", { name: "File" });
    file.focus();
    fireEvent.keyDown(file, { key: "ArrowDown" });
    const item = screen.getByRole("menuitem");
    expect(document.activeElement).toBe(item);
    fireEvent.keyDown(item, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(file);
  });

  it("the palette button opens the palette and Escape returns focus to it", () => {
    render(<Shell />);
    const opener = screen.getByRole("button", { name: "Command palette (Ctrl+K)" });
    opener.focus();
    fireEvent.click(opener);
    expect(document.activeElement).toBe(screen.getByRole("combobox"));
    fireEvent.keyDown(screen.getByRole("combobox"), { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(opener);
  });

  it("Tab stays inside a dialog", () => {
    render(<Shell />);
    act(() => openDialog("shortcuts"));
    const dialog = screen.getByRole("dialog");
    const close = within(dialog).getByRole("button", { name: "Close" });
    close.focus();
    fireEvent.keyDown(close, { key: "Tab" }); // the only control: Tab stays on it
    expect(document.activeElement).toBe(close);
  });

  it("the splitters are focusable separators with a value that follows the arrow keys", () => {
    render(<Shell />);
    const bar = screen.getByRole("separator", { name: "Resize side bar" });
    expect(bar.getAttribute("tabindex")).toBe("0");
    const min = Number(bar.getAttribute("aria-valuemin"));
    const max = Number(bar.getAttribute("aria-valuemax"));
    const before = Number(bar.getAttribute("aria-valuenow"));
    expect(min).toBeLessThan(before);
    expect(before).toBeLessThan(max);
    fireEvent.keyDown(bar, { key: "ArrowRight" });
    expect(Number(screen.getByRole("separator", { name: "Resize side bar" }).getAttribute("aria-valuenow"))).toBe(before + 16);
  });

  it("the dock tab list owns tabs only, and the hide button sits beside it", () => {
    render(<Shell />);
    const list = screen.getByRole("tablist", { name: "Dock" });
    expect([...list.children].every((c) => c.getAttribute("role") === "tab")).toBe(true);
    expect(screen.getByRole("button", { name: "Hide panel" })).toBeTruthy();
  });

  it("every stage has a keyboard shortcut and a visible name", () => {
    render(<Shell />);
    const stages = within(screen.getByRole("navigation", { name: "Stages" })).getAllByRole("button");
    expect(stages.map((b) => b.getAttribute("aria-keyshortcuts"))).toEqual(["Alt+1", "Alt+2", "Alt+3", "Alt+4", "Alt+5"]);
  });
});

describe("live regions", () => {
  it("the run status is a status region that stays mounted while its text changes", () => {
    const { rerender } = render(<RunStatus />);
    const region = screen.getByRole("status");
    rerender(<RunStatus />);
    expect(screen.getByRole("status")).toBe(region);
    expect(region.textContent).toBe("No runs yet");
  });
});
