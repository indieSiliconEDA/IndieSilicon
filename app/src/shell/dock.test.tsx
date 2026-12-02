import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { layoutStore, setStage } from "../core/layout.ts";
import { registerFeature, resetRegistry } from "../core/registry.ts";
import { STAGES } from "../core/stages.ts";
import { BottomPanel } from "./BottomPanel.tsx";

const stages = STAGES.map((s) => s.id);
const panel = (id: string, label: string, order: number) => ({ id, label, order, stages, component: () => <div>{label} body</div> });

beforeEach(() => {
  act(() => setStage("design"));
  act(() => layoutStore.set((s) => ({ ...s, bottomOpen: true, bottomPanel: "runs" })));
  registerFeature({
    id: "dock-demo",
    bottomPanels: [panel("runs", "Runs", 10), panel("logs", "Logs", 20), panel("messages", "Messages", 30), panel("terminal", "Terminal", 40)],
  });
});
afterEach(() => {
  cleanup();
  resetRegistry();
});

const tab = (name: string) => screen.getByRole("tab", { name });

describe("dock tab strip", () => {
  it("is a tab list with the selected tab, its panel and roving tabindex", () => {
    render(<BottomPanel />);
    const list = screen.getByRole("tablist", { name: "Dock" });
    expect(within(list).getAllByRole("tab").map((t) => t.textContent)).toEqual(["Runs", "Logs", "Messages", "Terminal"]);
    expect(tab("Runs").getAttribute("aria-selected")).toBe("true");
    expect(tab("Logs").getAttribute("aria-selected")).toBe("false");
    expect([tab("Runs"), tab("Logs")].map((t) => t.tabIndex)).toEqual([0, -1]);
    const body = screen.getByRole("tabpanel");
    expect(body.getAttribute("aria-labelledby")).toBe(tab("Runs").id);
    expect(tab("Runs").getAttribute("aria-controls")).toBe(body.id);
    expect(screen.getByText("Runs body")).toBeTruthy();
  });

  it("arrows, Home and End move and select a tab; a click selects too", () => {
    render(<BottomPanel />);
    fireEvent.keyDown(tab("Runs"), { key: "ArrowRight" });
    expect(layoutStore.get().bottomPanel).toBe("logs");
    expect(document.activeElement).toBe(tab("Logs"));
    fireEvent.keyDown(tab("Logs"), { key: "End" });
    expect(layoutStore.get().bottomPanel).toBe("terminal");
    fireEvent.keyDown(tab("Terminal"), { key: "ArrowRight" });
    expect(layoutStore.get().bottomPanel).toBe("runs");
    fireEvent.keyDown(tab("Runs"), { key: "ArrowLeft" });
    expect(layoutStore.get().bottomPanel).toBe("terminal");
    fireEvent.keyDown(tab("Terminal"), { key: "Home" });
    expect(layoutStore.get().bottomPanel).toBe("runs");
    fireEvent.click(tab("Messages"));
    expect(screen.getByText("Messages body")).toBeTruthy();
  });

  it("a layout that still names the old ids opens the renamed tabs", () => {
    act(() => layoutStore.set((s) => ({ ...s, bottomPanel: "output" })));
    const { unmount } = render(<BottomPanel />);
    expect(tab("Logs").getAttribute("aria-selected")).toBe("true");
    unmount();
    act(() => layoutStore.set((s) => ({ ...s, bottomPanel: "problems" })));
    render(<BottomPanel />);
    expect(tab("Messages").getAttribute("aria-selected")).toBe("true");
  });

  it("collapsing the dock leaves the tabs reachable and hides the panel", () => {
    render(<BottomPanel />);
    fireEvent.click(screen.getByRole("button", { name: "Hide panel" }));
    expect(screen.queryByRole("tabpanel")).toBeNull();
    expect(tab("Runs").getAttribute("aria-selected")).toBe("false");
    expect(tab("Runs").tabIndex).toBe(0);
  });
});
