import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { registerFeature, resetRegistry } from "../core/registry.ts";
import { useShortcuts } from "./useShortcuts.ts";

afterEach(() => {
  cleanup();
  resetRegistry();
});

function withRunCommand() {
  const run = vi.fn();
  registerFeature({ id: "test-run", commands: [{ id: "run.sim", title: "Simulate", run }] });
  return run;
}

describe("shortcuts", () => {
  it("F5 runs the simulation and stops the window reload", () => {
    const run = withRunCommand();
    renderHook(() => useShortcuts());
    const e = new KeyboardEvent("keydown", { key: "F5", cancelable: true });
    window.dispatchEvent(e);
    expect(run).toHaveBeenCalledTimes(1);
    expect(e.defaultPrevented).toBe(true);
  });

  it("Ctrl+F5 is left alone", () => {
    const run = withRunCommand();
    renderHook(() => useShortcuts());
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "F5", ctrlKey: true, cancelable: true }));
    expect(run).not.toHaveBeenCalled();
  });

  it("Ctrl+R and Ctrl+Shift+R never reload the app", () => {
    renderHook(() => useShortcuts());
    for (const shiftKey of [false, true]) {
      const e = new KeyboardEvent("keydown", { key: "r", code: "KeyR", ctrlKey: true, shiftKey, cancelable: true });
      window.dispatchEvent(e);
      expect(e.defaultPrevented).toBe(true);
    }
  });
});
