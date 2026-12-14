// The shell renders whatever features register. This test registers a throwaway feature,
// which is also the smallest example of how a Wave 2 feature plugs in.

import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { layoutStore } from "../core/layout.ts";
import { registerFeature, resetRegistry } from "../core/registry.ts";
import { openTab, tabsStore } from "../core/tabs.ts";
import { Shell } from "./Shell.tsx";

const run = vi.fn();

beforeEach(() => {
  layoutStore.set((s) => ({ ...s, leftActivity: "demo", rightActivity: null, bottomOpen: true, bottomPanel: "demo-panel" }));
  registerFeature({
    id: "demo",
    activities: [
      { id: "demo", label: "Demo", icon: <span>D</span>, view: () => <div>demo side bar</div> },
      { id: "chat", label: "Chat", icon: <span>C</span>, side: "right", view: () => <div>chat side bar</div> },
    ],
    bottomPanels: [
      { id: "demo-panel", label: "Demo panel", order: 10, component: () => <div>demo panel body</div>, Badge: () => <span>3</span> },
      { id: "other-panel", label: "Other", order: 20, component: () => <div>other panel body</div> },
    ],
    toolbar: [{ id: "demo.go", label: "Go", run }],
    statusItems: [{ id: "demo.status", side: "left", component: () => <span>status here</span> }],
    tabViews: [{ kind: "demo", component: ({ tab }) => <div>view of {tab.title}</div> }],
  });
});

afterEach(() => {
  cleanup();
  resetRegistry();
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
});

describe("Shell", () => {
  it("renders every slot a feature contributes", () => {
    render(<Shell />);
    expect(screen.getByText("demo side bar")).toBeTruthy();
    expect(screen.getByText("demo panel body")).toBeTruthy();
    expect(screen.getByText("status here")).toBeTruthy();
    expect(screen.getByRole("tab", { name: /Demo panel/ }).textContent).toContain("3");
    fireEvent.click(screen.getByRole("button", { name: "Go" }));
    expect(run).toHaveBeenCalledTimes(1);
  });

  it("switches bottom panels, and the left side bar stays open when its icon is clicked again", () => {
    render(<Shell />);
    fireEvent.click(screen.getByRole("tab", { name: "Other" }));
    expect(screen.getByText("other panel body")).toBeTruthy();
    expect(screen.queryByText("demo panel body")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Demo" }));
    expect(screen.getByText("demo side bar")).toBeTruthy();
  });

  it("opens the stage's first left view when none is open", () => {
    act(() => layoutStore.set((s) => ({ ...s, leftActivity: null })));
    render(<Shell />);
    expect(screen.getByText("demo side bar")).toBeTruthy();
    expect(layoutStore.get().leftActivity).toBe("demo");
  });

  it("opens the right side bar from its own activity bar", () => {
    render(<Shell />);
    expect(screen.queryByText("chat side bar")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Chat" }));
    expect(screen.getByText("chat side bar")).toBeTruthy();
  });

  it("renders tabs with the view registered for their kind", () => {
    render(<Shell />);
    openTab({ id: "t1", kind: "demo", title: "First" });
    openTab({ id: "t2", kind: "unknown", title: "Second" });
    // The last opened tab is active; its kind has no view.
    return Promise.resolve().then(() => {
      expect(screen.getByText(/No view is registered for tabs of kind "unknown"/)).toBeTruthy();
    });
  });
});

describe("rail buttons that open a tab", () => {
  it("is lit while its tab is in front and not otherwise", () => {
    registerFeature({
      id: "tabbtn",
      activities: [{ id: "dash", label: "Dashboard", icon: <span>H</span>, tab: "dash-tab", run: () => openTab({ id: "dash-tab", kind: "demo", title: "Dash" }) }],
    });
    render(<Shell />);
    const btn = () => screen.getByRole("button", { name: "Dashboard" });
    expect(btn().className).not.toContain("active");
    fireEvent.click(btn());
    expect(btn().className).toContain("active");
    expect(btn().getAttribute("aria-pressed")).toBe("true");
    act(() => openTab({ id: "other", kind: "demo", title: "Other" }));
    expect(btn().className).not.toContain("active");
  });
});
