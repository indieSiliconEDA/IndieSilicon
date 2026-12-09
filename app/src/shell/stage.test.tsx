import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { closeDialog } from "../core/dialogs.ts";
import { layoutStore, setStage, stageStore } from "../core/layout.ts";
import { registerFeature, resetRegistry } from "../core/registry.ts";
import { STAGES } from "../core/stages.ts";
import { tabsStore } from "../core/tabs.ts";
import { EMPTY_STATUS, parseProjectStatus, refreshProjectStatus, setStatusFetcher, statusStore } from "../features/stages/api.ts";
import { EMPTY_PROJECT, LEARNING_PROJECT, MIXED_PROJECT } from "../features/stages/fixtures.ts";
import type { ProjectStatus } from "../features/stages/types.ts";
import { projectStore } from "../features/project/api.ts";
import { fuzzyFilter } from "./fuzzy.ts";
import { MENUS } from "./menus.ts";
import { Shell } from "./Shell.tsx";

const calls: string[] = [];
const cmd = (id: string) => ({ id, title: `Title of ${id}`, run: () => void calls.push(id) });
const setStatus = (s: ProjectStatus) => act(() => statusStore.set(s));
const go = (stage: (typeof STAGES)[number]["id"]) => act(() => setStage(stage));
const everyStage = STAGES.map((s) => s.id);

beforeEach(() => {
  calls.length = 0;
  go("design");
  act(() => layoutStore.set((s) => ({ ...s, leftActivity: "explorer", rightActivity: null, bottomOpen: true, bottomPanel: "output" })));
  setStatus(EMPTY_STATUS);
  registerFeature({
    id: "demo",
    activities: [
      { id: "explorer", label: "Explorer", icon: <span>E</span>, stages: ["design"], view: () => <div>explorer view</div> },
      { id: "tests", label: "Tests", icon: <span>T</span>, stages: ["verify"], view: () => <div>tests view</div> },
      { id: "chat", label: "Chat", icon: <span>C</span>, side: "right", stages: ["design"], view: () => <div>chat view</div> },
      { id: "settings", label: "Settings", icon: <span>S</span>, position: "bottom", stages: everyStage, run: () => undefined },
    ],
    bottomPanels: [{ id: "output", label: "Output", stages: everyStage, component: () => <div>output body</div> }],
    toolbar: [
      { id: "lint", label: "Lint", stages: ["verify"], run: () => void calls.push("lint") },
      { id: "synth", label: "Synthesize", stages: ["synthesize"], run: () => undefined },
    ],
    commands: [cmd("alpha.open"), cmd("alpha.save"), cmd("beta.run")],
  });
});

afterEach(() => {
  cleanup();
  act(() => closeDialog());
  resetRegistry();
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
  projectStore.set({ info: null, tree: [], loading: false, error: null });
});

const stageButton = (label: string) => screen.getByRole("button", { name: new RegExp(`^${label}`) });
const stageButtons = () => within(screen.getByRole("navigation", { name: "Stages" })).getAllByRole("button");

describe("stage bar", () => {
  it("shows the five stages in order with the current one marked", () => {
    render(<Shell />);
    expect(stageButtons().map((b) => b.textContent!.replace(/, (Not run|Passing|Warnings|Failing)$/, ""))).toEqual(STAGES.map((s) => s.label));
    expect(stageButton("Design").getAttribute("aria-current")).toBe("step");
    expect(stageButton("Verify").getAttribute("aria-current")).toBeNull();
  });

  it("switches the stage by click and by Alt+1..5, filtering rail, dock and actions", () => {
    render(<Shell />);
    expect(screen.getByRole("button", { name: "Explorer" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Tests" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Lint" })).toBeNull();
    expect(screen.getByRole("button", { name: "Chat" })).toBeTruthy();

    fireEvent.click(stageButton("Verify"));
    expect(stageStore.get()).toBe("verify");
    expect(screen.queryByRole("button", { name: "Explorer" })).toBeNull();
    expect(screen.getByRole("button", { name: "Tests" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Lint" })).toBeTruthy();
    // The AI slot and the bottom icons stay in every stage.
    expect(screen.getByRole("button", { name: "Chat" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Settings" })).toBeTruthy();
    expect(screen.getByText("output body")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Lint" }));
    expect(calls).toEqual(["lint"]);

    for (const [n, s] of STAGES.entries()) {
      fireEvent.keyDown(window, { key: String(n + 1), code: `Digit${n + 1}`, altKey: true });
      expect(stageStore.get()).toBe(s.id);
    }
    fireEvent.keyDown(window, { key: "1", code: "Digit1", ctrlKey: true });
    expect(stageStore.get()).toBe("analyze");
  });

  it("restores each stage's own layout", () => {
    render(<Shell />);
    expect(screen.getByText("explorer view")).toBeTruthy();
    act(() => layoutStore.set((s) => ({ ...s, leftWidth: 333 }))); // widen in Design
    fireEvent.click(stageButton("Verify"));
    expect(screen.getByText("tests view")).toBeTruthy();
    expect(layoutStore.get().leftWidth).not.toBe(333);
    fireEvent.click(stageButton("Design"));
    expect(screen.getByText("explorer view")).toBeTruthy();
    expect(layoutStore.get().leftWidth).toBe(333); // Design kept its own width
    fireEvent.click(screen.getByRole("button", { name: "Explorer" })); // the left bar never collapses
    expect(screen.getByText("explorer view")).toBeTruthy();
  });

  it("is reachable from the keyboard: real buttons that stay in the tab order", () => {
    render(<Shell />);
    for (const b of stageButtons()) {
      expect(b.tagName).toBe("BUTTON");
      expect(b.getAttribute("tabindex")).toBeNull();
      expect(b.getAttribute("aria-keyshortcuts")).toMatch(/^Alt\+[1-5]$/);
    }
  });
});

describe("state dots", () => {
  const cases: [string, ProjectStatus, string[]][] = [
    ["empty project", EMPTY_PROJECT, ["Not run", "Not run", "Not run", "Not run", "Not run"]],
    ["sim ok, lint warnings, failed flow", MIXED_PROJECT, ["Passing", "Warnings", "Passing", "Failing", "Not run"]],
    ["Learning PDK, all ok", LEARNING_PROJECT, ["Passing", "Passing", "Passing", "Passing", "Passing"]],
  ];
  it.each(cases)("%s: every stage says its state in words", (_name, status, words) => {
    setStatus(status);
    render(<Shell />);
    expect(stageButtons().map((b, i) => b.textContent!.replace(`${STAGES[i]!.label}, `, ""))).toEqual(words);
  });

  it("shows the stage summary from the core in the action strip", () => {
    setStatus(MIXED_PROJECT);
    render(<Shell />);
    go("verify");
    expect(within(screen.getByRole("toolbar", { name: "Stage actions" })).getByText("Simulation passed, 2 lint warnings")).toBeTruthy();
  });

  it("degrades to 'not run' when the command is missing, fails or answers nonsense", async () => {
    projectStore.set({ info: { root: "C:/p" } as never, tree: [], loading: false, error: null });
    const prev = setStatusFetcher(() => Promise.reject(new Error("unknown command")));
    setStatus(MIXED_PROJECT);
    await refreshProjectStatus();
    expect(statusStore.get()).toEqual(EMPTY_STATUS);
    setStatusFetcher(() => Promise.resolve({ stages: [{ stage: "verify", state: "weird" }, { stage: "analyze", state: "ok", summary: 4 }], pdk_class: 7 }));
    await refreshProjectStatus();
    expect(statusStore.get().stages.map((s) => s.state)).toEqual(["not_run", "not_run", "not_run", "not_run", "ok"]);
    expect(statusStore.get().pdk_class).toBeNull();
    setStatusFetcher(() => Promise.resolve(MIXED_PROJECT));
    await refreshProjectStatus();
    expect(statusStore.get()).toEqual(parseProjectStatus(MIXED_PROJECT));
    setStatusFetcher(prev);
  });
});

describe("Learning-PDK strip (rule 5)", () => {
  it("shows on Implement and Analyze for a learning PDK only, with no tapeout wording", () => {
    setStatus(LEARNING_PROJECT);
    render(<Shell />);
    for (const s of STAGES) {
      go(s.id);
      const strip = screen.queryByRole("note");
      if (s.id === "implement" || s.id === "analyze") {
        expect(strip?.textContent).toContain("Learning PDK: results are for study only.");
      } else {
        expect(strip).toBeNull();
      }
      expect(document.body.textContent).not.toMatch(/tape-?out|manufactur/i);
    }
  });

  it("stays away for a fab PDK and for no project", () => {
    render(<Shell />);
    for (const status of [MIXED_PROJECT, EMPTY_PROJECT]) {
      setStatus(status);
      go("implement");
      expect(screen.queryByRole("note")).toBeNull();
    }
  });
});

describe("command palette", () => {
  it("filters fuzzily, moves with the arrows and runs with Enter", async () => {
    render(<Shell />);
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const input = screen.getByRole("combobox", { name: "Search commands" });
    expect(document.activeElement).toBe(input);
    expect(screen.getAllByRole("option").length).toBe(3);

    fireEvent.change(input, { target: { value: "asv" } });
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["Title of alpha.savealpha.save"]);
    fireEvent.change(input, { target: { value: "zzz" } });
    expect(screen.getByText("No command matches.")).toBeTruthy();

    fireEvent.change(input, { target: { value: "" } });
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(screen.getAllByRole("option")[1]!.getAttribute("aria-selected")).toBe("true");
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "ArrowDown" }); // wraps around
    expect(screen.getAllByRole("option")[0]!.getAttribute("aria-selected")).toBe("true");
    fireEvent.keyDown(input, { key: "ArrowUp" });
    fireEvent.keyDown(input, { key: "Enter" });
    await Promise.resolve();
    await Promise.resolve();
    expect(calls).toEqual(["beta.run"]);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("closes with Escape and is not opened by a key the editor already took", () => {
    render(<Shell />);
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    fireEvent.keyDown(screen.getByRole("combobox"), { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    const taken = new KeyboardEvent("keydown", { key: "k", ctrlKey: true, cancelable: true, bubbles: true });
    taken.preventDefault();
    window.dispatchEvent(taken);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("ranks word starts above scattered letters", () => {
    expect(fuzzyFilter(["Show or hide the dock", "Run the whole flow", "Run lint"], "rl", (s) => s)[0]).toBe("Run lint");
  });
});

describe("menu bar", () => {
  const all = MENUS.flatMap((m) => m.entries.map((e) => e.command));

  it("shows only items whose command exists, and hides empty menus", () => {
    registerFeature({ id: "some", commands: [cmd("editor.save"), cmd("stage.go.verify")] });
    render(<Shell />);
    const bar = screen.getByRole("navigation", { name: "Application menu" });
    expect(within(bar).getAllByRole("button").map((b) => b.textContent)).toEqual(["File", "View"]);
    fireEvent.click(within(bar).getByRole("button", { name: "File" }));
    expect(screen.getAllByRole("menuitem").map((i) => i.textContent)).toEqual(["Save (Ctrl+S)"]);
  });

  it("each item runs its command", () => {
    registerFeature({ id: "everything", commands: all.map(cmd) });
    render(<Shell />);
    const bar = screen.getByRole("navigation", { name: "Application menu" });
    const ran: string[] = [];
    for (const m of MENUS) {
      for (const e of m.entries) {
        if (e.command === "palette.open" || e.command === "help.shortcuts" || e.command === "help.about") continue;
        fireEvent.click(within(bar).getByRole("button", { name: m.label }));
        const item = screen.getAllByRole("menuitem").find((i) => i.textContent!.startsWith(e.label))!;
        expect(item, e.label).toBeTruthy();
        fireEvent.click(item);
        ran.push(e.command);
      }
    }
    expect(calls).toEqual(ran);
  });
});

describe("inspector slot", () => {
  it("renders nothing until a feature registers an inspector for the stage", () => {
    render(<Shell />);
    expect(screen.queryByRole("complementary", { name: "Inspector" })).toBeNull();
    act(() => registerFeature({ id: "insp", inspectors: [{ id: "insp.a", label: "Selection", stages: ["verify"], component: () => <div>inspector body</div> }] }));
    expect(screen.queryByText("inspector body")).toBeNull();
    go("verify");
    expect(screen.getByRole("complementary", { name: "Inspector" }).textContent).toContain("inspector body");
  });
});
