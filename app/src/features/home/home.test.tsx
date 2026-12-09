// The Home page, built against the Rust-written fixtures (ipc/fixtures): a new project, a mixed one and
// a Learning-PDK project where every stage passes.

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { resetRegistry, runCommand } from "../../core/registry.ts";
import { tabsStore } from "../../core/tabs.ts";
import { parseProjectStatus, parseProjectSummary, parseRecentProjects, setApi } from "../../ipc/index.ts";
import type { IndieApi, ProjectStatus, ProjectSummary } from "../../ipc/index.ts";
import { MENUS } from "../../shell/menus.ts";
import { closeNewProject, newProjectStore, projectStore } from "../project/api.ts";
import { NewProjectDialog } from "../project/NewProjectForm.tsx";
import { EMPTY_STATUS, statusStore } from "../stages/api.ts";
import { recentStore, removeRecent, startHome, summaryStore } from "./api.ts";
import { CurrentProjectCard, HealthCard, LastRunCard, QuickStart, RecentTable } from "./cards.tsx";
import { DASH } from "./format.ts";
import { HomeTab } from "./HomeTab.tsx";

const fixtures = import.meta.glob("../../ipc/fixtures/*.json", { eager: true, import: "default" });
const fx = (name: string): unknown => fixtures[`../../ipc/fixtures/${name}`];
const summary = (kind: "empty" | "mixed" | "learning"): ProjectSummary => parseProjectSummary(fx(`project_summary_${kind}.json`));
const status = (kind: "empty" | "mixed" | "learning"): ProjectStatus => parseProjectStatus(fx(`project_status_${kind}.json`));
const recent = () => parseRecentProjects(fx("recent_projects.json"));

const FORBIDDEN = /tapeout|manufacturing|ready for fab|\d\s*%/i;

function openProject(name: string, s: ProjectSummary, st: ProjectStatus) {
  act(() => {
    projectStore.set({ info: { name, root: `C:/work/${name}`, top: s.top, backends: [] }, tree: [], loading: false, error: null });
    summaryStore.set(s);
    statusStore.set(st);
  });
}

beforeEach(() => {
  act(() => {
    projectStore.set({ info: null, tree: [], loading: false, error: null });
    summaryStore.set(null);
    recentStore.set([]);
    statusStore.set(EMPTY_STATUS);
    tabsStore.set({ tabs: [], activeId: null, dirty: {} });
  });
});
afterEach(() => {
  cleanup();
  closeNewProject();
  resetRegistry();
});

describe("cards", () => {
  it("Share to community opens the post through the app, and says so when the browser cannot open", async () => {
    const onShare = vi.fn(async () => undefined);
    const { unmount } = render(<CurrentProjectCard summary={summary("mixed")} onShare={onShare} />);
    fireEvent.click(screen.getByRole("button", { name: "Share to community" }));
    expect(onShare).toHaveBeenCalledOnce();
    unmount();
    render(<CurrentProjectCard summary={summary("mixed")} onShare={async () => Promise.reject(new Error("no browser"))} />);
    fireEvent.click(screen.getByRole("button", { name: "Share to community" }));
    expect((await screen.findByRole("alert")).textContent).toContain("no browser");
  });

  it("no Share button without a project", () => {
    render(<CurrentProjectCard summary={null} onShare={async () => undefined} />);
    expect(screen.queryByRole("button", { name: "Share to community" })).toBeNull();
  });

  it("empty project: every number is a dash, nothing passes", () => {
    render(
      <>
        <CurrentProjectCard summary={summary("empty")} />
        <LastRunCard summary={summary("empty")} />
        <HealthCard status={status("empty")} />
      </>,
    );
    const lastRun = within(screen.getByRole("region", { name: "Last run" }));
    for (const label of ["Cells", "Area", "WNS", "Fmax", "Finished"]) {
      expect(lastRun.getByText(label).closest("div")!.textContent).toBe(`${label}${DASH}`);
    }
    const current = within(screen.getByRole("region", { name: "Current project" }));
    expect(current.getByText("Target process").closest("div")!.textContent).toBe(`Target process${DASH}`);
    expect(current.getByText("Constraints").closest("div")!.textContent).toBe(`Constraints${DASH}`);
    expect(current.getByText("Language").closest("div")!.textContent).toBe("LanguageSystemVerilog");
    expect(screen.getByText("0 of 5 stages passing")).toBeTruthy();
    expect(screen.getAllByText("Not run")).toHaveLength(5);
  });

  it("mixed project: real numbers, dashes where the core sent null, state words", () => {
    render(
      <>
        <CurrentProjectCard summary={summary("mixed")} />
        <LastRunCard summary={summary("mixed")} />
        <HealthCard status={status("mixed")} />
      </>,
    );
    const lastRun = within(screen.getByRole("region", { name: "Last run" }));
    expect(lastRun.getByText("Cells").closest("div")!.textContent).toBe("Cells1204");
    expect(lastRun.getByText("Area").closest("div")!.textContent).toBe(`Area${DASH}`); // null stays a dash
    expect(lastRun.getByText("WNS").closest("div")!.textContent).toBe("WNS-0.4 ns");
    expect(lastRun.getByText("Fmax").closest("div")!.textContent).toBe("Fmax96.2 MHz");
    expect(lastRun.getByText("Failed")).toBeTruthy();
    expect(screen.getByText("clk at 10 ns")).toBeTruthy();
    const health = within(screen.getByRole("region", { name: "Design health" }));
    expect(health.getByText("2 of 5 stages passing")).toBeTruthy();
    const rows = health.getAllByRole("listitem").map((li) => li.textContent);
    expect(rows).toEqual(["LintWarnings", "SimPassing", "SynthPassing", "ImplementFailing", "AnalyzeNot run"]);
  });

  it("Design health is a count and a checklist, never a percentage", () => {
    render(<HealthCard status={status("learning")} />);
    expect(screen.getByText("5 of 5 stages passing")).toBeTruthy();
    expect(document.body.textContent).not.toMatch(/%/);
  });

  it("the missing summary (not loaded yet) reads as dashes, not as zero", () => {
    render(<LastRunCard summary={null} />);
    expect(screen.getByText("Cells").closest("div")!.textContent).toBe(`Cells${DASH}`);
  });
});

describe("quick start", () => {
  const base = { simReason: null, synthReason: null, onNew: vi.fn(), onOpen: vi.fn(), onSim: vi.fn(), onSynth: vi.fn() };

  it("has exactly four tiles and no Import Design", () => {
    render(<QuickStart {...base} />);
    expect(screen.getAllByRole("button").map((b) => b.querySelector(".home-tile__title")?.textContent)).toEqual(["New Project", "Open Project", "Run Simulation", "Run Synthesis"]);
    expect(screen.queryByText(/import/i)).toBeNull();
  });

  it("disables the run tiles with a visible reason; New and Open stay enabled", () => {
    render(<QuickStart {...base} simReason="Open a project first" synthReason="Open a project first" />);
    const sim = screen.getByRole("button", { name: /Run Simulation/ }) as HTMLButtonElement;
    expect(sim.disabled).toBe(true);
    expect(sim.textContent).toContain("Open a project first");
    expect(sim.getAttribute("aria-describedby")).toBeTruthy();
    expect((screen.getByRole("button", { name: /New Project/ }) as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: /Open Project/ }));
    expect(base.onOpen).toHaveBeenCalled();
  });
});

describe("recent designs", () => {
  it("lists the rows with state words and opens a project on click or Enter", () => {
    const onOpen = vi.fn();
    render(<RecentTable rows={recent()} onOpen={onOpen} onRemove={vi.fn()} />);
    const rows = screen.getAllByRole("row").slice(1);
    expect(rows).toHaveLength(4);
    expect(rows.map((r) => within(r).getByText(/^(Passed|Failed|Not run|Unreadable)$/).textContent)).toEqual(["Failed", "Passed", "Not run", "Unreadable"]);
    expect(within(rows[1]!).getByText("Learning")).toBeTruthy();
    fireEvent.click(rows[0]!);
    expect(onOpen).toHaveBeenLastCalledWith("C:/work/uart_tx");
    fireEvent.keyDown(rows[2]!, { key: "Enter" });
    expect(onOpen).toHaveBeenLastCalledWith("C:/work/blink");
  });

  it("removing a row does not open it", () => {
    const onOpen = vi.fn();
    const onRemove = vi.fn();
    render(<RecentTable rows={recent()} onOpen={onOpen} onRemove={onRemove} />);
    const button = screen.getByRole("button", { name: "Remove counter from the list" });
    fireEvent.keyDown(button, { key: "Enter" });
    fireEvent.click(button);
    expect(onRemove).toHaveBeenCalledWith("C:/work/counter");
    expect(onOpen).not.toHaveBeenCalled();
  });

  it("shows an empty state with no rows", () => {
    render(<RecentTable rows={[]} onOpen={vi.fn()} onRemove={vi.fn()} />);
    expect(screen.getByText("No recent designs")).toBeTruthy();
    expect(screen.queryByRole("table")).toBeNull();
  });

  it("removeRecent asks the core, then reloads the list", async () => {
    const recentRemove = vi.fn(() => Promise.resolve());
    const recentProjects = vi.fn(() => Promise.resolve(recent().slice(1)));
    setApi({ recentRemove, recentProjects } as unknown as IndieApi);
    await removeRecent("C:/work/uart_tx");
    expect(recentRemove).toHaveBeenCalledWith("C:/work/uart_tx");
    expect(recentStore.get().map((r) => r.name)).toEqual(["counter", "blink", "old"]);
  });
});

describe("Home tab", () => {
  it("without a project shows Welcome, Quick start and Recent designs only", () => {
    act(() => recentStore.set(recent()));
    render(<HomeTab />);
    expect(screen.getByRole("heading", { name: "Welcome to IndieSilicon Studio" })).toBeTruthy();
    expect(screen.getByRole("region", { name: "Quick start" })).toBeTruthy();
    expect(screen.getByRole("region", { name: "Recent designs" })).toBeTruthy();
    for (const name of ["Current project", "Last run", "Design health"]) expect(screen.queryByRole("region", { name })).toBeNull();
    expect((screen.getByRole("button", { name: /Run Synthesis/ }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.queryByRole("note")).toBeNull();
  });

  it("with a project shows the three cards and enables the run tiles", () => {
    openProject("uart_tx", summary("mixed"), status("mixed"));
    render(<HomeTab />);
    for (const name of ["Current project", "Last run", "Design health"]) expect(screen.getByRole("region", { name })).toBeTruthy();
    expect((screen.getByRole("button", { name: /Run Simulation/ }) as HTMLButtonElement).disabled).toBe(false);
    expect(screen.queryByRole("note")).toBeNull(); // a Fab PDK has no Learning banner
  });

  it("Learning PDK with every stage passing: amber banner, and no tapeout or manufacturing wording anywhere", () => {
    act(() => recentStore.set(recent()));
    openProject("counter", summary("learning"), status("learning"));
    render(<HomeTab />);
    const banner = screen.getByRole("note");
    expect(banner.textContent).toContain("Learning PDK");
    expect(banner.textContent).toContain(summary("learning").learning_note!);
    expect(screen.getByText("5 of 5 stages passing")).toBeTruthy();
    const text = document.body.textContent!;
    expect(text).not.toMatch(FORBIDDEN);
    // Also the accessible names (aria-label, title) of every element.
    const names = [...document.body.querySelectorAll("[aria-label],[title]")].map((e) => `${e.getAttribute("aria-label")} ${e.getAttribute("title")}`).join(" ");
    expect(names).not.toMatch(FORBIDDEN);
  });
});

describe("launch and commands", () => {
  it("opens the Home tab on launch and records a newly opened project in the recent list", async () => {
    const recentAdd = vi.fn(() => Promise.resolve());
    const recentProjects = vi.fn(() => Promise.resolve(recent()));
    setApi({ recentAdd, recentProjects, projectSummary: vi.fn(() => Promise.resolve(summary("mixed"))) } as unknown as IndieApi);
    const stop = startHome();
    expect(tabsStore.get().tabs).toEqual([{ id: "home", kind: "home", title: "Home" }]);
    await waitFor(() => expect(recentStore.get()).toHaveLength(4));
    act(() => projectStore.set({ info: { name: "uart_tx", root: "C:/work/uart_tx", top: "uart_tx", backends: [] }, tree: [], loading: false, error: null }));
    await waitFor(() => expect(recentAdd).toHaveBeenCalledWith("C:/work/uart_tx"));
    await waitFor(() => expect(summaryStore.get()?.name).toBe("uart_tx"));
    stop();
  });

  it("the New Project tile and the project.new command (File menu) open the one dialog", async () => {
    setApi({ listTemplates: () => Promise.resolve([]) } as unknown as IndieApi);
    await import("../project/index.tsx");
    expect(MENUS.find((m) => m.label === "File")!.entries.some((e) => e.command === "project.new")).toBe(true);
    expect(MENUS.find((m) => m.label === "View")!.entries.some((e) => e.command === "home.open")).toBe(true);
    render(
      <>
        <HomeTab />
        <NewProjectDialog />
      </>,
    );
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /New Project/ }));
    expect(screen.getByRole("dialog", { name: "New project" })).toBeTruthy();
    act(() => closeNewProject());
    expect(screen.queryByRole("dialog")).toBeNull();
    await act(async () => void (await runCommand("project.new")));
    expect(newProjectStore.get()).toBe(true);
  });
});
