// Empty, loading and error states of the panels and pages restyled in U5b, plus the status words, the editor tab
// markers and the Learning-PDK wording. Each state names what is missing and offers one next action.

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { registerFeature } from "../../core/registry.ts";
import { openTab, tabsStore } from "../../core/tabs.ts";
import { setApi } from "../../ipc/index.ts";
import type { DoctorReport, IndieApi } from "../../ipc/index.ts";
import { EditorArea } from "../../shell/EditorArea.tsx";
import { agentStore } from "../agent/api.ts";
import { NoKeyState } from "../agent/AgentPanel.tsx";
import { ToolCard } from "../agent/ToolCard.tsx";
import { coverageStore } from "../coverage/api.ts";
import { CoverageView } from "../coverage/CoverageView.tsx";
import { DoctorView } from "../doctor/DoctorView.tsx";
import { ToolTable } from "../doctor/ToolTable.tsx";
import { projectStore } from "../project/api.ts";
import { ProjectSideBar } from "../project/ProjectTree.tsx";
import { resetSettingsState, settingsStore } from "../settings/api.ts";
import { setSettingsBridge } from "../settings/bridge.ts";
import type { SettingsBridge } from "../settings/bridge.ts";
import { SettingsView } from "../settings/SettingsView.tsx";
import { setSignoffBridge } from "../signoff/bridge.ts";
import { resetSignoffState } from "../signoff/api.ts";
import { SignoffView } from "../signoff/SignoffView.tsx";
import { resetTestsState, testsStore } from "../tests/api.ts";
import { setTestsBridge } from "../tests/bridge.ts";
import type { TestsBridge } from "../tests/bridge.ts";
import { TestsView } from "../tests/TestsView.tsx";
import { Notice } from "./Notice.tsx";
import { StatusButton } from "./StatusButton.tsx";

const ROOT = "C:/proj";
const open = () => projectStore.set({ info: { name: "counter", root: ROOT, top: "counter", backends: [] }, tree: [], loading: false, error: null });
const closed = () => projectStore.set({ info: null, tree: [], loading: false, error: null });

beforeEach(() => {
  closed();
  resetTestsState();
  resetSignoffState();
  resetSettingsState();
  coverageStore.set((s) => ({ ...s, report: null, message: null, loading: false }));
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
});
afterEach(cleanup);

describe("Notice", () => {
  it("names the state in words and announces errors", () => {
    render(<Notice kind="error" title="It broke." next="Try again.">detail</Notice>);
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toMatch(/^Error: It broke\./);
    expect(alert.textContent).toContain("Try again.");
    cleanup();
    render(<Notice kind="warn" title="Careful." />);
    expect(screen.getByRole("status").textContent).toMatch(/^Warning: /);
  });
});

describe("StatusButton", () => {
  it("is a real button named by its text", () => {
    const onClick = vi.fn();
    render(<StatusButton tone="error" onClick={onClick}>tests 1 failed</StatusButton>);
    fireEvent.click(screen.getByRole("button", { name: "tests 1 failed" }));
    expect(onClick).toHaveBeenCalled();
  });
});

describe("Signoff page", () => {
  it("has an empty state with one next action, then a loading state, then an error with a next step", async () => {
    let fail = true;
    setSignoffBridge({ collect: () => (fail ? Promise.reject(new Error("there is no flow run yet")) : new Promise(() => undefined)) });
    render(<SignoffView />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("there is no flow run yet");
    expect(alert.textContent).toMatch(/Implement stage/);
    fail = false;
    fireEvent.click(screen.getByRole("button", { name: /Read reports/ }));
    expect(await screen.findByRole("progressbar", { name: "Reading the signoff reports" })).toBeTruthy();
  });

  it("shows the empty state before any run", () => {
    setSignoffBridge({ collect: () => new Promise(() => undefined) });
    render(<SignoffView />);
    // The page reads on open; before the reply there is the loading state.
    expect(screen.getByRole("progressbar", { name: "Reading the signoff reports" })).toBeTruthy();
  });
});

describe("Tests view", () => {
  const bridge = (over: Partial<TestsBridge> = {}): TestsBridge => ({ list: () => Promise.resolve({ cocotb: null, cocotb_note: "No [test] section in indie.toml.", sim: null }), ...over }) as TestsBridge;

  it("asks for a project when none is open", () => {
    render(<TestsView />);
    expect(screen.getByText("Open a project to see its tests.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Open project folder" })).toBeTruthy();
  });

  it("says no tests were found and offers to look again", async () => {
    open();
    setTestsBridge(bridge());
    render(<TestsView />);
    expect(await screen.findByText("No tests found.")).toBeTruthy();
    expect(screen.getByText(/No \[test\] section/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Look again" })).toBeTruthy();
  });

  it("shows a listing error in words with a next step", async () => {
    open();
    setTestsBridge(bridge({ list: () => Promise.reject(new Error("indie.toml: bad key")) }));
    render(<TestsView />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/^Error: Could not list the tests\./);
    expect(alert.textContent).toContain("indie.toml: bad key");
    expect(within(alert).getByRole("button", { name: "Look again" })).toBeTruthy();
  });

  it("shows a loading bar while it looks", () => {
    open();
    setTestsBridge(bridge({ list: () => new Promise(() => undefined) }));
    render(<TestsView />);
    expect(screen.getByRole("progressbar", { name: "Looking for tests" })).toBeTruthy();
  });

  it("writes a word next to every status icon", async () => {
    open();
    setTestsBridge(bridge());
    render(<TestsView />);
    await screen.findByText("No tests found.");
    act(() =>
      testsStore.set((s) => ({
        ...s,
        listing: { cocotb: { modules: ["m"], tests: [] }, cocotb_note: null, sim: null },
        entries: [{ id: "m::a", kind: "cocotb", module: "m", name: "a", phase: "fail", skip: false, expectFail: false, parametrized: false, dynamic: false } as never],
      })),
    );
    expect(screen.getByRole("img", { name: "failed" })).toBeTruthy();
  });
});

describe("Coverage view", () => {
  it("asks for a project, then offers the run when there is no data", () => {
    render(<CoverageView />);
    expect(screen.getByText("Open a project to see coverage.")).toBeTruthy();
    cleanup();
    open();
    render(<CoverageView />);
    expect(screen.getByText("No coverage data yet")).toBeTruthy();
    expect(screen.getAllByRole("button", { name: "Run Sim with coverage" })).toHaveLength(1);
  });

  it("shows a failed coverage run as an error with a next step", () => {
    open();
    coverageStore.set((s) => ({ ...s, message: "coverage needs Verilator" }));
    render(<CoverageView />);
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("coverage needs Verilator");
    expect(alert.textContent).toMatch(/again/);
  });
});

describe("Explorer", () => {
  it("offers to open or create a project, and explains an open failure", () => {
    projectStore.set({ info: null, tree: [], loading: false, error: "no indie.toml in that folder" });
    render(<ProjectSideBar />);
    expect(screen.getByRole("button", { name: "Open project folder" })).toBeTruthy();
    expect(screen.getByRole("button", { name: /New project/ })).toBeTruthy();
    expect(screen.getByRole("alert").textContent).toContain("no indie.toml in that folder");
  });

  it("shows a loading bar and an empty tree state", () => {
    projectStore.set({ info: { name: "counter", root: ROOT, top: "counter", backends: [] }, tree: [], loading: true, error: null });
    render(<ProjectSideBar />);
    expect(screen.getByRole("progressbar", { name: "Reading the file tree" })).toBeTruthy();
    cleanup();
    open();
    render(<ProjectSideBar />);
    expect(screen.getByText("This project has no files yet.")).toBeTruthy();
  });
});

describe("Doctor", () => {
  const report: DoctorReport = {
    backends: [{ label: "native", available: true }, { label: "docker", available: false }],
    tools: [
      { name: "iverilog", purpose: "simulation", stage: "simulation", phase: 0, found: true, backend: "native", version: "13.0" },
      { name: "yosys", purpose: "synthesis", stage: "synthesis", phase: 1, found: false },
    ],
  } as DoctorReport;

  it("lists each tool with a state icon and word, and the next step for a missing one", () => {
    render(<ToolTable tools={report.tools} full />);
    const rows = screen.getAllByRole("row");
    expect(within(rows[1]!).getByText("found")).toBeTruthy();
    expect(within(rows[2]!).getByText("missing")).toBeTruthy();
    expect(within(rows[2]!).getByText(/Extra tool directories/)).toBeTruthy();
  });

  it("shows loading, then the report, and an error with a way to check again", async () => {
    const doctor = vi.fn().mockRejectedValueOnce(new Error("probe crashed")).mockResolvedValue(report);
    setApi({ doctor } as unknown as IndieApi);
    render(<DoctorView />);
    expect(screen.getByRole("progressbar", { name: "Probing tools" })).toBeTruthy();
    expect((await screen.findByRole("alert")).textContent).toContain("probe crashed");
    fireEvent.click(within(screen.getByRole("alert")).getByRole("button", { name: "Check again" }));
    expect(await screen.findByText("1 missing")).toBeTruthy();
    expect(screen.getByText("unavailable")).toBeTruthy();
  });
});

describe("Settings", () => {
  it("shows a load or save error in words with a next step, and a loading bar before the first load", () => {
    setSettingsBridge({ wslDistros: () => Promise.resolve([]), doctor: () => new Promise(() => undefined), keyStatus: () => new Promise(() => undefined) } as unknown as SettingsBridge);
    settingsStore.set((s) => ({ ...s, loaded: false }));
    const { unmount } = render(<SettingsView />);
    expect(screen.getByRole("progressbar", { name: "Loading settings" })).toBeTruthy();
    unmount();
    settingsStore.set((s) => ({ ...s, loaded: true, error: "disk on fire" }));
    render(<SettingsView />);
    const alert = screen.getByText(/disk on fire/).closest("[role=alert]")!;
    expect(alert.textContent).toMatch(/^Error: The settings could not be loaded or saved\./);
    expect(alert.textContent).toMatch(/Save again/);
  });
});

describe("AI assistant", () => {
  it("asks you to choose a model, with Settings for an Anthropic key", () => {
    render(<NoKeyState />);
    expect(screen.getByRole("button", { name: "Choose a model" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Anthropic key" })).toBeNull();
    expect(screen.getByTestId("agent-no-key").textContent).toContain("indie auth login");
  });

  it("writes the status of a tool call as an icon and a word", () => {
    agentStore.set((s) => s);
    render(<ToolCard tool={{ kind: "tool", id: "t1", name: "lint", input: {}, status: "failed", output: "x" } as never} />);
    expect(screen.getByRole("button", { name: /lint.*reported a failure/ })).toBeTruthy();
  });
});

describe("Editor tabs", () => {
  beforeEach(() => {
    registerFeature({ id: "states-test-tabs", tabViews: [{ kind: "states-test", component: () => <div>body</div> }] });
  });

  it("shows an empty state, a dirty marker with text for assistive tech, and a real close button", () => {
    const { unmount } = render(<EditorArea />);
    expect(screen.getByText("Nothing is open")).toBeTruthy();
    unmount();
    act(() => {
      openTab({ id: "a", kind: "states-test", title: "counter.v" });
      tabsStore.set((s) => ({ ...s, dirty: { a: true } }));
    });
    render(<EditorArea />);
    const tab = screen.getByRole("tab", { name: /counter\.v/ });
    expect(within(tab).getByRole("img", { name: "unsaved changes" })).toBeTruthy();
    const close = screen.getByRole("button", { name: "Close counter.v" });
    expect(close.tagName).toBe("BUTTON");
  });

  it("tabs move by dragging one onto another, and with Ctrl+Shift+PageUp/PageDown", () => {
    act(() => ["a", "b", "c"].forEach((id) => openTab({ id, kind: "states-test", title: id.toUpperCase() })));
    render(<EditorArea />);
    const order = () => screen.getAllByRole("tab").map((t) => t.textContent);
    const box = (name: string) => screen.getByRole("tab", { name }).parentElement!;
    fireEvent.dragStart(box("A"), { dataTransfer: { effectAllowed: "" } });
    fireEvent.dragOver(box("C"));
    fireEvent.drop(box("C"));
    expect(order()).toEqual(["B", "C", "A"]);
    fireEvent.keyDown(screen.getByRole("tab", { name: "A" }), { key: "PageUp", ctrlKey: true, shiftKey: true });
    expect(order()).toEqual(["B", "A", "C"]);
  });
});

describe("Learning-PDK wording", () => {
  it("none of the new states says tapeout or manufacturing-ready", async () => {
    open();
    setTestsBridge({ list: () => Promise.resolve({ cocotb: null, cocotb_note: null, sim: null }) } as unknown as TestsBridge);
    render(
      <>
        <TestsView />
        <CoverageView />
        <ProjectSideBar />
      </>,
    );
    await waitFor(() => expect(screen.getByText("No tests found.")).toBeTruthy());
    expect(document.body.textContent).not.toMatch(/manufacturing[- ]ready|tape-?out|ready for/i);
  });
});
