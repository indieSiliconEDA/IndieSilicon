import { act, cleanup, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { contributions } from "../../core/registry.ts";
import type { ProjectSummary } from "../../ipc/types.ts";
import { summaryStore } from "../home/api.ts";
import { projectStore } from "../project/api.ts";
import { openTinyTapeout, ttStore } from "./api.ts";
import { setTapeoutBridge } from "./bridge.ts";
import type { Outcome, Prepared, TapeoutBridge, TtEvent } from "./bridge.ts";
import { TinyTapeoutTab } from "./TinyTapeoutTab.tsx";
import "./index.tsx";

const ROOT = "C:/proj";
const PREPARED: Prepared = {
  name: "tt_um_you_counter",
  already: false,
  mapping: ["clk <- clk", "rst_n <- !rst", "uo_out[3:0] <- count"],
  remote: "https://github.com/you/counter",
  edits: [{ path: "info.yaml", unified_diff: "--- a/info.yaml\n+++ b/info.yaml\n@@ -0,0 +1 @@\n+top_module: tt_um_you_counter\n", rationale: "Tiny Tapeout's project file" }],
};
const OUTCOME: Outcome = { package: `${ROOT}/tt_submission/pkg.zip`, steps: ["harden"], ready: { ready: true, blockers: [], notes: [] } };

function fakeBridge(over: Partial<TapeoutBridge> = {}): TapeoutBridge & { emit: (e: TtEvent) => void } {
  let listener: ((e: TtEvent) => void) | null = null;
  return {
    status: vi.fn(async () => ({ supported: true, pdk: "gf180mcuD", origin: null })),
    prepare: vi.fn(async () => PREPARED),
    apply: vi.fn(async () => "Tiny Tapeout export: tt_um_you_counter"),
    export: vi.fn(async () => {
      listener?.({ kind: "step", text: "Hardening with Tiny Tapeout's flow" });
      return OUTCOME;
    }),
    cancel: vi.fn(async () => undefined),
    reveal: vi.fn(async () => undefined),
    onEvent: vi.fn(async (cb: (e: TtEvent) => void) => {
      listener = cb;
      return () => (listener = null);
    }),
    emit: (e) => listener?.(e),
    ...over,
  };
}

const summary = (pdk: string, pdk_class: "fab" | "learning") => ({ pdk, pdk_class }) as ProjectSummary;

beforeEach(() => {
  projectStore.set({ info: { name: "counter", root: ROOT, top: "counter", backends: [] }, tree: [], loading: false, error: null });
});

afterEach(() => {
  cleanup();
  summaryStore.set(null);
  projectStore.set({ info: null, tree: [], loading: false, error: null });
});

describe("toolbar button (rule 5)", () => {
  const status = () => {
    const action = contributions.toolbar().find((a) => a.id === "tinytapeout.open");
    if (!action?.useStatus) throw new Error("no Tiny Tapeout action");
    return renderHook(() => action.useStatus!()).result.current;
  };

  it("is shown for a Fab PDK Tiny Tapeout builds on", () => {
    summaryStore.set(summary("gf180mcuD", "fab"));
    expect(status()).toEqual({ enabled: true, hidden: false });
  });

  it("is hidden for a Learning PDK and for a Fab PDK Tiny Tapeout does not build on", () => {
    summaryStore.set(summary("asap7", "learning"));
    expect(status().hidden).toBe(true);
    summaryStore.set(summary("icsprout55", "fab"));
    expect(status().hidden).toBe(true);
    summaryStore.set(null);
    expect(status().hidden).toBe(true);
  });
});

describe("the tab", () => {
  it("lists the steps to do, from creating the repository to submitting", async () => {
    setTapeoutBridge(fakeBridge());
    await act(() => openTinyTapeout());
    render(<TinyTapeoutTab />);
    const steps = screen.getByText("How to do it").closest("details")!;
    expect(steps.querySelectorAll("li")).toHaveLength(5);
    expect(steps.textContent).toContain("git push -u origin main");
    expect(steps.textContent).toContain("gds.yaml");
  });

  it("proposes, waits for approval, then commits and exports", async () => {
    const b = fakeBridge();
    setTapeoutBridge(b);
    await act(() => openTinyTapeout());
    render(<TinyTapeoutTab />);

    const button = screen.getByRole("button", { name: /Export to Tiny Tapeout/ });
    expect(button).toHaveProperty("disabled", true);
    fireEvent.change(screen.getByLabelText("GitHub repository for this design"), { target: { value: PREPARED.remote } });
    fireEvent.click(button);

    await screen.findByText("tt_um_you_counter");
    expect(b.prepare).toHaveBeenCalledWith(ROOT, PREPARED.remote);
    expect(screen.getByText("rst_n <- !rst")).toBeTruthy();
    expect(b.apply).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Approve and export" }));
    await screen.findByText("Package built");
    expect(b.apply).toHaveBeenCalledWith(ROOT);
    expect(b.export).toHaveBeenCalledWith(ROOT);
    expect(ttStore.get().steps).toEqual(["Hardening with Tiny Tapeout's flow"]);

    fireEvent.click(screen.getByRole("button", { name: "Open folder" }));
    expect(b.reveal).toHaveBeenCalledWith(ROOT, OUTCOME.package);
  });

  it("Cancel on the review writes nothing", async () => {
    const b = fakeBridge({ status: vi.fn(async () => ({ supported: true, pdk: "sky130A", origin: PREPARED.remote })) });
    setTapeoutBridge(b);
    await act(() => openTinyTapeout());
    render(<TinyTapeoutTab />);
    expect(screen.getByLabelText("GitHub repository for this design")).toHaveProperty("value", PREPARED.remote);
    fireEvent.click(screen.getByRole("button", { name: /Export to Tiny Tapeout/ }));
    await screen.findByText("tt_um_you_counter");
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(b.apply).not.toHaveBeenCalled();
    expect(ttStore.get().phase).toBe("idle");
  });

  it("Cancel while reading the design stops it (rule 6)", async () => {
    let fail: (e: Error) => void = () => undefined;
    const b = fakeBridge({ prepare: vi.fn(() => new Promise<Prepared>((_, reject) => (fail = reject))) });
    b.cancel = vi.fn(async () => fail(new Error("cancelled")));
    setTapeoutBridge(b);
    await act(() => openTinyTapeout());
    render(<TinyTapeoutTab />);
    fireEvent.change(screen.getByLabelText("GitHub repository for this design"), { target: { value: PREPARED.remote } });
    fireEvent.click(screen.getByRole("button", { name: /Export to Tiny Tapeout/ }));
    fireEvent.click(await screen.findByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(ttStore.get().phase).toBe("failed"));
    expect(b.cancel).toHaveBeenCalled();
    expect(b.apply).not.toHaveBeenCalled();
  });

  it("shows why it stopped", async () => {
    setTapeoutBridge(fakeBridge({ apply: vi.fn(async () => Promise.reject(new Error("git does not know who you are yet"))) }));
    await act(() => openTinyTapeout());
    render(<TinyTapeoutTab />);
    fireEvent.change(screen.getByLabelText("GitHub repository for this design"), { target: { value: PREPARED.remote } });
    fireEvent.click(screen.getByRole("button", { name: /Export to Tiny Tapeout/ }));
    fireEvent.click(await screen.findByRole("button", { name: "Approve and export" }));
    await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("git does not know who you are yet"));
  });

  it("says nothing about tapeout when the PDK is not one Tiny Tapeout builds on", async () => {
    setTapeoutBridge(fakeBridge({ status: vi.fn(async () => ({ supported: false, pdk: "asap7", origin: null })) }));
    await act(() => openTinyTapeout());
    render(<TinyTapeoutTab />);
    expect(document.body.textContent).not.toMatch(/tape-?out|shuttle|manufactur/i);
    expect(screen.queryByRole("button")).toBeNull();
  });
});
