import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { layoutStore, panelId } from "../../core/layout.ts";
import { parseDockRuns, parseRunLog, setApi, setDockApi } from "../../ipc/index.ts";
import type { DockApi, DockRun, IndieApi, RunRecord } from "../../ipc/index.ts";
import { projectStore } from "../project/api.ts";
import { runsStore } from "./api.ts";
import { LIVE, LOG_BYTES, dockStore, pickLogTarget, refreshRuns, runIdOf, visibleRuns } from "./dock.ts";
import { fmtDuration, fmtStart, splitLog } from "./format.ts";
import { LogsPanel } from "./LogsPanel.tsx";
import { RunsPanel } from "./RunsPanel.tsx";
import { RunStatus } from "./RunsUi.tsx";

const fixtures = import.meta.glob("../../ipc/fixtures/*.json", { eager: true, import: "default" });
const RUNS: DockRun[] = parseDockRuns(fixtures["../../ipc/fixtures/runs_list.json"]);
const LOG = parseRunLog(fixtures["../../ipc/fixtures/run_log.json"]);
const ROOT = "C:/proj";

let dock: { [K in keyof DockApi]: ReturnType<typeof vi.fn<DockApi[K]>> };
let cancelOp: ReturnType<typeof vi.fn>;

const reset = () => {
  runsStore.set({ current: null, lines: [], dropped: 0, latest: {}, last: null });
  dockStore.set({ runs: [], refreshing: false, error: null, selected: null });
  layoutStore.set((s) => ({ ...s, bottomPanel: "runs", bottomOpen: true, bottomHeight: 240 }));
};

beforeEach(() => {
  projectStore.set({ info: { name: "p", root: ROOT, top: "uart_tx", backends: [] }, tree: [], loading: false, error: null });
  dock = {
    runsList: vi.fn<DockApi["runsList"]>(() => Promise.resolve(RUNS)),
    runLog: vi.fn<DockApi["runLog"]>(() => Promise.resolve({ ...LOG, truncated: false })),
  };
  setDockApi(dock);
  cancelOp = vi.fn(() => Promise.resolve(true));
  setApi({ cancelOp } as unknown as IndieApi);
  reset();
});
afterEach(() => {
  cleanup();
  reset();
  projectStore.set({ info: null, tree: [], loading: false, error: null });
});

const loaded = async () => {
  await act(() => refreshRuns());
};
const rowOf = (re: RegExp) => screen.getByRole("row", { name: re });

describe("Runs tab", () => {
  it("lists every operation newest first, from the core's rows, with status as icon and word", async () => {
    await loaded();
    expect(dock.runsList).toHaveBeenCalledWith(ROOT, 300);
    render(<RunsPanel />);
    const rows = screen.getAllByRole("row").slice(1);
    expect(rows).toHaveLength(5);
    expect(rows.map((r) => within(r).getAllByRole("cell")[1]!.textContent)).toEqual(["Synthesize", "Flow", "Lint", "Simulate", "Simulate"]);
    const lint = within(rowOf(/Lint/)).getAllByRole("cell").map((c) => c.textContent);
    expect(lint).toEqual(["3", "Lint", "uart_tx", "Failed", "420 ms", expect.stringMatching(/^2026-11-26 \d\d:\d\d$/)]);
    for (const word of ["Incomplete", "Cancelled", "Failed", "Passed", "Corrupt"]) expect(screen.getAllByText(word).length).toBeGreaterThan(0);
    // The word sits next to an icon, so the state never depends on colour alone.
    expect(within(rowOf(/Lint/)).getByText("Failed").closest(".ui-pill")?.querySelector("svg")).toBeTruthy();
  });

  it("shows a live row for the running operation with elapsed time and a Cancel button that uses the existing cancel", async () => {
    await loaded();
    act(() => runsStore.set((s) => ({ ...s, current: { runId: "run-1", op: "synth", cancelling: false } })));
    render(<RunsPanel />);
    // The scan lists the run that is going as incomplete: the live row stands in for it.
    expect(screen.getAllByRole("row").slice(1)).toHaveLength(5);
    const live = rowOf(/Synthesize/);
    expect(within(live).getByText("Running")).toBeTruthy();
    expect(within(live).getAllByRole("cell")[0]!.textContent).toBe("5");
    expect(within(live).getAllByRole("cell")[4]!.textContent).toMatch(/ms|s$/);
    fireEvent.click(within(live).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(cancelOp).toHaveBeenCalledWith("run-1"));
    expect(runsStore.get().current?.cancelling).toBe(true);
    expect(within(rowOf(/Synthesize/)).getByText("Cancelling")).toBeTruthy();
    expect(within(rowOf(/Synthesize/)).queryByRole("button", { name: "Cancel" })).toBeNull();
  });

  it("Cancel works from the keyboard and does not open the row", async () => {
    await loaded();
    act(() => runsStore.set((s) => ({ ...s, current: { runId: "run-2", op: "sim", cancelling: false } })));
    render(<RunsPanel />);
    const button = screen.getByRole("button", { name: "Cancel" });
    fireEvent.keyDown(button, { key: "Enter" });
    fireEvent.click(button); // what the browser does for Enter on a button
    await waitFor(() => expect(cancelOp).toHaveBeenCalledTimes(1));
    expect(layoutStore.get().bottomPanel).toBe("runs");
  });

  it("selecting a row selects that run for the Logs tab; double-click and Enter open it", async () => {
    await loaded();
    render(<RunsPanel />);
    fireEvent.click(rowOf(/Lint/));
    expect(dockStore.get().selected).toBe("lint/20261126-100200");
    expect(rowOf(/Lint/).getAttribute("aria-selected")).toBe("true");
    expect(layoutStore.get().bottomPanel).toBe("runs");

    fireEvent.doubleClick(rowOf(/Lint/));
    expect(layoutStore.get()).toMatchObject({ bottomPanel: "logs", bottomOpen: true });

    layoutStore.set((s) => ({ ...s, bottomPanel: "runs" }));
    fireEvent.keyDown(rowOf(/Flow/), { key: "Enter" });
    expect(dockStore.get().selected).toBe("flow/20261126-100300");
    expect(layoutStore.get().bottomPanel).toBe("logs");
  });

  it("arrow keys move the selection through the rows", async () => {
    await loaded();
    render(<RunsPanel />);
    fireEvent.click(rowOf(/Flow/));
    fireEvent.keyDown(rowOf(/Flow/), { key: "ArrowDown" });
    expect(dockStore.get().selected).toBe("lint/20261126-100200");
    fireEvent.keyDown(rowOf(/Lint/), { key: "ArrowUp" });
    fireEvent.keyDown(rowOf(/Flow/), { key: "ArrowUp" });
    expect(dockStore.get().selected).toBe("synth/20261126-100400");
    fireEvent.keyDown(rowOf(/Synthesize/), { key: "ArrowUp" });
    expect(dockStore.get().selected).toBe("synth/20261126-100400");
  });

  it("clicking the last run in the status bar opens its log", async () => {
    const record = { op: "sim", ok: false, summary: "FAIL (2 problem(s))", duration_ms: 40, run_dir: "C:/proj/runs/sim/20261208-223912", diagnostics: [], metrics: {}, artifacts: [], commands: [] };
    runsStore.set((s) => ({ ...s, last: { op: "sim", record: record as unknown as RunRecord } }));
    layoutStore.set((s) => ({ ...s, bottomPanel: "runs" }));
    render(<RunStatus />);
    fireEvent.click(screen.getByRole("button", { name: /sim: FAIL/ }));
    await waitFor(() => expect(dockStore.get().selected).toBe("sim/20261208-223912"));
    expect(layoutStore.get().bottomPanel).toBe(panelId("logs"));
  });

  it("has empty states and reports a list that could not be read", async () => {
    dock.runsList.mockRejectedValueOnce(new Error("no runs folder"));
    await loaded();
    render(<RunsPanel />);
    expect(screen.getByText(/Could not read the run list: no runs folder/)).toBeTruthy();
    expect(screen.getByText(/No runs yet/)).toBeTruthy();
    cleanup();
    projectStore.set({ info: null, tree: [], loading: false, error: null });
    await loaded();
    render(<RunsPanel />);
    expect(screen.getByText("Open a project to see its runs.")).toBeTruthy();
  });
});

describe("Logs tab", () => {
  it("shows the log of the selected run, read through the core", async () => {
    await loaded();
    dockStore.set((s) => ({ ...s, selected: "sim/20261126-100100" }));
    render(<LogsPanel />);
    await screen.findByText("PASS");
    expect(dock.runLog).toHaveBeenCalledWith(ROOT, "sim", "20261126-100100", LOG_BYTES);
    expect(screen.getByText("sim #2, 20261126-100100")).toBeTruthy();
  });

  it("defaults to the latest run of any operation", async () => {
    await loaded();
    render(<LogsPanel />);
    await screen.findByText("PASS");
    expect(dock.runLog).toHaveBeenCalledWith(ROOT, "synth", "20261126-100400", LOG_BYTES);
  });

  it("streams the live run from the runs store and follows a new run", async () => {
    await loaded();
    dockStore.set((s) => ({ ...s, selected: "sim/20261126-100100" }));
    act(() => runsStore.set((s) => ({ ...s, current: { runId: "r", op: "lint", cancelling: false }, lines: [{ id: 1, kind: "stdout", text: "linting rtl/a.v" }] })));
    dockStore.set((s) => ({ ...s, selected: LIVE }));
    render(<LogsPanel />);
    expect(screen.getByText("linting rtl/a.v")).toBeTruthy();
    expect(screen.getByText(/lint running \(live\)/)).toBeTruthy();
    expect(dock.runLog).not.toHaveBeenCalled();
    act(() => runsStore.set((s) => ({ ...s, lines: [...s.lines, { id: 2, kind: "stdout", text: "second line" }] })));
    expect(screen.getByText("second line")).toBeTruthy();
  });

  it("finds text: match count, next and previous, and the Enter key", async () => {
    act(() =>
      runsStore.set((s) => ({
        ...s,
        lines: ["alpha", "error one", "beta", "ERROR two", "gamma", "error three"].map((text, id) => ({ id, kind: "stdout" as const, text })),
      })),
    );
    render(<LogsPanel />);
    const find = screen.getByRole("searchbox", { name: "Find in log" });
    fireEvent.change(find, { target: { value: "error" } });
    expect(screen.getByText("1 of 3")).toBeTruthy();
    const current = () => document.querySelector(".logv__line--current")?.textContent;
    expect(current()).toBe("error one");
    fireEvent.click(screen.getByRole("button", { name: "Next match" }));
    expect(screen.getByText("2 of 3")).toBeTruthy();
    expect(current()).toBe("ERROR two");
    fireEvent.click(screen.getByRole("button", { name: "Next match" }));
    fireEvent.click(screen.getByRole("button", { name: "Next match" }));
    expect(screen.getByText("1 of 3")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Previous match" }));
    expect(screen.getByText("3 of 3")).toBeTruthy();
    fireEvent.keyDown(find, { key: "Enter", shiftKey: true });
    expect(screen.getByText("2 of 3")).toBeTruthy();
    expect(document.querySelectorAll(".logv__line--match")).toHaveLength(3);
    fireEvent.change(find, { target: { value: "zzz" } });
    expect(screen.getByText("No matches")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Next match" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("has a follow toggle that a search turns off, and a Copy button", async () => {
    act(() => runsStore.set((s) => ({ ...s, lines: [{ id: 1, kind: "stdout", text: "one" }, { id: 2, kind: "stderr", text: "two" }] })));
    const writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    render(<LogsPanel />);
    const follow = screen.getByRole("button", { name: /Follow output/ });
    expect(follow.getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(follow);
    expect(follow.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(follow);
    fireEvent.change(screen.getByRole("searchbox", { name: "Find in log" }), { target: { value: "two" } });
    expect(follow.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(screen.getByRole("button", { name: /Copy/ }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("one\ntwo"));
    await screen.findByRole("button", { name: /Copied/ });
  });

  it("renders only the lines in view for a 20,000 line log", async () => {
    const lines = Array.from({ length: 20_000 }, (_, id) => ({ id, kind: "stdout" as const, text: `line ${id}` }));
    act(() => runsStore.set((s) => ({ ...s, lines })));
    const { container } = render(<LogsPanel />);
    const rendered = container.querySelectorAll(".logv__line").length;
    expect(rendered).toBeGreaterThan(5);
    expect(rendered).toBeLessThan(80);
    expect((container.querySelector(".logv__space") as HTMLElement).style.height).toBe(`${20_000 * 18}px`);
    // Searching still counts every line, not only the rendered ones.
    fireEvent.change(screen.getByRole("searchbox", { name: "Find in log" }), { target: { value: "line 1999" } });
    expect(screen.getByText("1 of 11")).toBeTruthy();
  });

  it("says when the log was cut and when it cannot be read", async () => {
    dock.runLog.mockResolvedValueOnce({ text: "tail\n", truncated: true, total_bytes: 9 * 1024 * 1024 });
    await loaded();
    dockStore.set((s) => ({ ...s, selected: "sim/20261126-100100" }));
    render(<LogsPanel />);
    await screen.findByText("tail");
    expect(screen.getByText(/Showing the end of the log \(2\.0 MB of 9\.0 MB\)/)).toBeTruthy();
    expect(screen.getByText(/runs\/sim\/20261126-100100\/log\.txt/)).toBeTruthy();
    cleanup();
    dock.runLog.mockRejectedValueOnce(new Error("no log for run sim/20261126-100000"));
    dockStore.set((s) => ({ ...s, selected: "sim/20261126-100000" }));
    render(<LogsPanel />);
    await screen.findByText(/Could not read the log: no log for run/);
  });

  it("shows Open waveform as the primary action after a run that left a waveform, and a long line carries its full text", () => {
    const long = `$finish called at 200 (1s) ${"C:/very/long/path/".repeat(8)}tb_counter.v:31`;
    act(() => {
      runsStore.set((s) => ({
        ...s,
        lines: [{ id: 1, kind: "info", text: long }],
        last: { op: "sim", record: { op: "sim", ok: true, summary: "PASS", run_dir: "runs/sim/1", started: "2026-11-26T10:00:00+00:00", duration_ms: 1, commands: [], diagnostics: [], metrics: {}, artifacts: [`${ROOT}/runs/sim/1/waves.vcd`] } },
      }));
    });
    render(<LogsPanel />);
    expect(screen.getByRole("button", { name: "Open waveform" }).className).toContain("ui-btn--primary");
    expect(screen.getByTitle(long)).toBeTruthy();
  });

  it("keeps the old Output behaviour for this session's run: hint when empty, Clear, Schematic after a synth", () => {
    render(<LogsPanel />);
    expect(screen.getByText("Run Lint, Sim or Synth to see output here.")).toBeTruthy();
    cleanup();
    act(() => runsStore.set((s) => ({ ...s, lines: [{ id: 1, kind: "info", text: "[indie] done" }], dropped: 7 })));
    render(<LogsPanel />);
    expect(screen.getByText(/7 earlier lines are hidden/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Clear" }));
    expect(runsStore.get().lines).toEqual([]);
  });
});

describe("pure helpers", () => {
  const base = { selected: null, runs: RUNS, running: false, sessionRunId: null, hasStoreLines: false, refreshing: false };

  it("pickLogTarget: live and just-ended session runs use the stream, every other run is read from disk", () => {
    expect(pickLogTarget({ ...base, selected: LIVE })).toEqual({ kind: "store" });
    expect(pickLogTarget({ ...base, running: true })).toEqual({ kind: "store" });
    expect(pickLogTarget({ ...base, selected: "sim/20261126-100100" })).toMatchObject({ kind: "disk", run: { number: 2 } });
    expect(pickLogTarget({ ...base, selected: "sim/gone" })).toEqual({ kind: "missing" });
    expect(pickLogTarget(base)).toMatchObject({ kind: "disk", run: { id: "synth/20261126-100400" } });
    const session = { ...base, hasStoreLines: true, sessionRunId: "synth/20261126-100400" };
    expect(pickLogTarget(session)).toEqual({ kind: "store" });
    // Something newer than this session's run (a flow run, for example) is read from disk.
    expect(pickLogTarget({ ...session, sessionRunId: "sim/older" })).toMatchObject({ kind: "disk" });
    expect(pickLogTarget({ ...session, sessionRunId: "sim/older", refreshing: true })).toEqual({ kind: "store" });
    expect(pickLogTarget({ ...base, runs: [] })).toEqual({ kind: "store" });
  });

  it("visibleRuns hides only the incomplete entry of the running operation", () => {
    expect(visibleRuns(RUNS, null).shown).toHaveLength(5);
    const { shown, hidden } = visibleRuns(RUNS, { op: "synth" });
    expect(shown).toHaveLength(4);
    expect(hidden?.number).toBe(5);
    expect(visibleRuns(RUNS, { op: "sim" }).shown).toHaveLength(5);
  });

  it("runIdOf, splitLog and the formatters", () => {
    expect(runIdOf({ run_dir: "C:\\proj\\runs\\sim\\20261126-100100" } as never)).toBe("sim/20261126-100100");
    expect(runIdOf(undefined)).toBeNull();
    expect(splitLog("$ [native] iverilog a.v\r\n[indie] ok\nplain\n").map((l) => l.kind)).toEqual(["command", "info", "stdout"]);
    expect(splitLog("")).toEqual([]);
    expect([fmtDuration(420), fmtDuration(1800), fmtDuration(61_500)]).toEqual(["420 ms", "1.8 s", "1 m 01 s"]);
    expect(fmtStart(null)).toBe("-");
    expect(fmtStart("not a date")).toBe("-");
  });
});
