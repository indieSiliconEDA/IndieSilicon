import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";

import { OptimizationPanel } from "./OptimizationPanel.tsx";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

beforeEach(() => vi.mocked(invoke).mockReset());

it("requires an explicit approval of the displayed configuration diff", async () => {
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command !== "optimization") return null;
    const action = (args as { action: { kind: string } }).action;
    if (action.kind === "list") {
      return [{ id: "night", state: "waiting_for_approval", used_runs: 3, max_runs: 6,
        charged_seconds: 120, max_seconds: 43200, frontier: [2], last_step: null,
        worker_error: null, attempts: [] }];
    }
    if (action.kind === "propose") return "+RUN_POST_GRT_RESIZER_TIMING = true";
    return null;
  });
  render(<OptimizationPanel root="/design" />);
  fireEvent.click(await screen.findByRole("button", { name: "Review configuration change" }));
  expect(await screen.findByText("+RUN_POST_GRT_RESIZER_TIMING = true")).toBeTruthy();
  expect(vi.mocked(invoke).mock.calls.some(([command, args]) => command === "optimization" &&
    (args as { action: { kind: string } }).action.kind === "apply")).toBe(false);
  fireEvent.click(screen.getByRole("button", { name: "Approve and apply" }));
  expect(invoke).toHaveBeenCalledWith("optimization", {
    root: "/design",
    action: {
      kind: "apply",
      id: "night",
      reviewed_diff: "+RUN_POST_GRT_RESIZER_TIMING = true",
    },
  });
});
