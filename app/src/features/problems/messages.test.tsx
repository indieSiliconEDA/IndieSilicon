import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { layoutStore } from "../../core/layout.ts";
import type { Diagnostic, RunRecord } from "../../ipc/index.ts";
import { projectStore } from "../project/api.ts";
import { runsStore } from "../runs/api.ts";
import { ProblemCounts, ProblemsBadge, ProblemsPanel } from "./ProblemsPanel.tsx";
import * as problemsApi from "./api.ts";

const ROOT = "C:/proj";
const d = (severity: Diagnostic["severity"], message: string, file?: string, line?: number): Diagnostic => ({
  severity,
  tool: "verilator",
  message,
  ...(file ? { file: `${ROOT}/${file}` } : {}),
  ...(line ? { line } : {}),
});
const record = (op: string, diagnostics: Diagnostic[]): RunRecord => ({
  op,
  ok: false,
  summary: "",
  run_dir: `${ROOT}/runs/${op}/1`,
  started: "2026-11-26T10:00:00+00:00",
  duration_ms: 1,
  commands: [],
  diagnostics,
  metrics: {},
  artifacts: [],
});

const load = () =>
  act(() =>
    runsStore.set((s) => ({
      ...s,
      latest: {
        lint: record("lint", [d("error", "syntax error", "rtl/a.v", 3), d("warning", "unused signal x", "rtl/a.v", 9), d("note", "general note")]),
        synth: record("synth", [d("error", "latch inferred", "rtl/b.v", 5), d("warning", "wide mux", "rtl/b.v", 7), d("note", "ran abc", "rtl/b.v", 8)]),
      },
    })),
  );

beforeEach(() => projectStore.set({ info: { name: "p", root: ROOT, top: "t", backends: [] }, tree: [], loading: false, error: null }));
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  runsStore.set({ current: null, lines: [], dropped: 0, latest: {}, last: null });
  layoutStore.set((s) => ({ ...s, bottomPanel: "logs" }));
  projectStore.set({ info: null, tree: [], loading: false, error: null });
});

describe("Messages tab", () => {
  it("shows severity chips with counts and lists every diagnostic grouped by file", () => {
    load();
    render(<ProblemsPanel />);
    const chips = screen.getByRole("toolbar", { name: "Message filters" });
    expect(within(chips).getByRole("button", { name: /Errors/ }).textContent).toBe("Errors2");
    expect(within(chips).getByRole("button", { name: /Warnings/ }).textContent).toBe("Warnings2");
    expect(within(chips).getByRole("button", { name: /Info/ }).textContent).toBe("Info2");
    expect(screen.getAllByRole("listitem")).toHaveLength(6);
    expect(screen.getAllByRole("heading", { level: 4 }).map((h) => h.textContent)).toEqual(["rtl/a.v 2", "rtl/b.v 3", "No file 1"]);
  });

  it("filters by severity (chips are toggles), by text, and can list without groups", () => {
    load();
    render(<ProblemsPanel />);
    const errors = screen.getByRole("button", { name: /Errors/ });
    expect(errors.getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(errors);
    expect(errors.getAttribute("aria-pressed")).toBe("false");
    expect(screen.queryByText("syntax error")).toBeNull();
    expect(screen.getByText("unused signal x")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Warnings/ }));
    fireEvent.click(screen.getByRole("button", { name: /Info/ }));
    expect(screen.getByText("No message matches the filters.")).toBeTruthy();
    for (const n of [/Errors/, /Warnings/, /Info/]) fireEvent.click(screen.getByRole("button", { name: n }));
    const find = screen.getByRole("searchbox", { name: "Find in messages" });
    fireEvent.change(find, { target: { value: "LATCH" } });
    expect(screen.getAllByRole("listitem")).toHaveLength(1);
    fireEvent.change(find, { target: { value: "rtl/a.v" } });
    expect(screen.getAllByRole("listitem")).toHaveLength(2);
    fireEvent.change(find, { target: { value: "" } });
    fireEvent.click(screen.getByRole("button", { name: "Group by file" }));
    expect(screen.queryAllByRole("heading", { level: 4 })).toHaveLength(0);
    expect(screen.getAllByRole("listitem")).toHaveLength(6);
  });

  it("clicking a message opens its source location; one without a file is not clickable", () => {
    load();
    const open = vi.spyOn(problemsApi, "openProblem").mockImplementation(() => undefined);
    render(<ProblemsPanel />);
    fireEvent.click(screen.getByText("latch inferred"));
    expect(open).toHaveBeenCalledWith(expect.objectContaining({ message: "latch inferred", line: 5 }));
    expect(screen.getByText("rtl/b.v:5")).toBeTruthy();
    expect((screen.getByText("general note").closest("button") as HTMLButtonElement).disabled).toBe(true);
  });

  it("says so when there is nothing to show", () => {
    render(<ProblemsPanel />);
    expect(screen.getByText(/No messages/)).toBeTruthy();
  });
});

describe("count badge and status bar counts", () => {
  it("the tab badge counts errors and warnings and names the split for a screen reader", () => {
    const { container, rerender } = render(<ProblemsBadge />);
    expect(container.textContent).toBe("");
    load();
    rerender(<ProblemsBadge />);
    expect(container.querySelector("[aria-hidden]")?.textContent).toBe("4");
    expect(container.querySelector(".sr-only")?.textContent).toContain("2 errors, 2 warnings");
    expect(container.querySelector(".badge--error")).toBeTruthy();
  });

  it("the status bar shows the counts, also at zero, and opens the Messages tab", () => {
    const { unmount } = render(<ProblemCounts />);
    expect(screen.getByRole("button", { name: "0 errors, 0 warnings. Open Messages" })).toBeTruthy();
    unmount();
    load();
    layoutStore.set((s) => ({ ...s, bottomPanel: "runs", bottomOpen: false }));
    render(<ProblemCounts />);
    const b = screen.getByRole("button", { name: "2 errors, 2 warnings. Open Messages" });
    expect(b.textContent).toBe("22");
    fireEvent.click(b);
    expect(layoutStore.get()).toMatchObject({ bottomPanel: "messages", bottomOpen: true });
  });
});
