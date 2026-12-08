// The Autopilot's "which steps will run" list: one line per step from core, flow and signoff
// lead to the Implement stage when they need setup, and nothing is guessed when core cannot say.

import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import axe from "axe-core";
import { afterEach, describe, expect, it, vi } from "vitest";

import { setStage, stageStore } from "../../core/layout.ts";
import { Readiness, parseReadiness, setReadinessFetcher } from "./Readiness.tsx";
import type { StepReadiness } from "./Readiness.tsx";

const NO_PDK: StepReadiness[] = [
  { step: "lint", state: "ready", note: null },
  { step: "sim", state: "ready", note: null },
  { step: "formal", state: "skipped", note: "no assertions in the RTL" },
  { step: "synth", state: "ready", note: null },
  { step: "flow", state: "needs", note: "choose a PDK (Implement, top right)" },
  { step: "signoff", state: "needs", note: "choose a PDK (Implement, top right)" },
];

afterEach(() => {
  cleanup();
  act(() => setStage("design"));
});

describe("the Autopilot readiness list", () => {
  it("shows each step as ready, needs setup or skipped, with core's short note", async () => {
    const fetch = vi.fn(async () => NO_PDK);
    setReadinessFetcher(fetch);
    const { container } = render(<Readiness root="/p" writesDesign refreshKey={1} />);
    const list = await screen.findByRole("list", { name: "Which steps will run" });
    const rows = within(list).getAllByRole("listitem").map((li) => li.textContent);
    expect(rows).toEqual([
      "Lintready",
      "Simulationready",
      "Formalskippedno assertions in the RTL",
      "Synthesisready",
      "Flowneeds setupchoose a PDK (Implement, top right)",
      "Signoffneeds setupchoose a PDK (Implement, top right)",
    ]);
    expect(fetch).toHaveBeenCalledWith("/p", true);
    // Flow's note takes you to where it is set up.
    fireEvent.click(within(list).getAllByRole("button", { name: /choose a PDK/ })[0]!);
    expect(stageStore.get()).toBe("implement");
    const r = await axe.run(container, { rules: { "color-contrast": { enabled: false } } });
    expect(r.violations.map((v) => v.id)).toEqual([]);
  });

  it("asks again when the project file changes, and shows nothing when core cannot say", async () => {
    const fetch = vi.fn(async () => NO_PDK);
    setReadinessFetcher(fetch);
    const { rerender } = render(<Readiness root="/p" writesDesign={false} refreshKey={1} />);
    await screen.findByRole("list");
    rerender(<Readiness root="/p" writesDesign={false} refreshKey={2} />);
    await act(async () => undefined);
    expect(fetch).toHaveBeenCalledTimes(2);
    cleanup();
    setReadinessFetcher(async () => {
      throw new Error("no indie.toml");
    });
    const { container } = render(<Readiness root="/p" writesDesign refreshKey={3} />);
    await act(async () => undefined);
    expect(container.innerHTML).toBe("");
  });

  it("parses core's list and refuses an unknown step", () => {
    expect(parseReadiness([{ step: "flow", state: "needs", note: "set the clock (Implement, Tasks)" }])).toEqual([{ step: "flow", state: "needs", note: "set the clock (Implement, Tasks)" }]);
    expect(() => parseReadiness([{ step: "tapeout", state: "ready", note: null }])).toThrow();
    expect(() => parseReadiness({})).toThrow();
  });
});
