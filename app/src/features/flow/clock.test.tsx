// The Clock form of the Implement Tasks panel: it offers the top's inputs (clock-like first), writes
// [constraints] through core, reads the flow again (so "needs a [constraints] section" goes away),
// keeps what was there when core refuses, and opens indie.toml for writing it by hand.

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import axe from "axe-core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { projectStore } from "../project/api.ts";
import * as editor from "../editor/api.ts";
import { loadFlow, resetFlow } from "./api.ts";
import { setFlowBridge } from "./bridge.ts";
import type { FlowBridge } from "./bridge.ts";
import { ClockForm } from "./ClockForm.tsx";
import { parseClockInfo, setClockBridge } from "./clockBridge.ts";
import type { Clock, ClockBridge } from "./clockBridge.ts";
import type { FlowInfo } from "./types.ts";

const ROOT = "/proj";
let onDisk: Clock | null;
let clock: { info: ReturnType<typeof vi.fn>; set: ReturnType<typeof vi.fn> };
let steps: ReturnType<typeof vi.fn>;

const flowInfo = (): FlowInfo => ({
  flow: "librelane",
  pdk: "sky130A",
  pdk_class: "Fab",
  banner: null,
  manufacturable: true,
  steps: [],
  note: onDisk ? null : "indie.toml needs a [constraints] section (clock_port, clock_period_ns) to run a flow",
});

beforeEach(async () => {
  onDisk = null;
  clock = {
    info: vi.fn(async () => ({ top: "edgedetect", constraints: onDisk, inputs: ["clk", "rst", "data_in"] })),
    set: vi.fn(async (_root: string, clock_port: string, clock_period_ns: number) => {
      onDisk = { clock_port, clock_period_ns };
      return onDisk;
    }),
  };
  setClockBridge(clock as unknown as ClockBridge);
  steps = vi.fn(async () => flowInfo());
  setFlowBridge({ steps, run: vi.fn(), cancel: vi.fn(), runs: vi.fn(async () => []), diff: vi.fn(), onEvent: vi.fn(async () => () => undefined) } as unknown as FlowBridge);
  projectStore.set({ info: { name: "t", root: ROOT, top: "edgedetect", backends: [] }, tree: [], loading: false, error: null });
  resetFlow();
  await act(async () => loadFlow());
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  projectStore.set({ info: null, tree: [], loading: false, error: null });
});

const form = () => screen.getByRole("form", { name: "Clock" });
const save = () => within(form()).getByRole("button", { name: "Save clock" }) as HTMLButtonElement;

describe("the Clock form", () => {
  it("with no [constraints]: picks the clock from the top's inputs, saves through core and reads the flow again", async () => {
    render(<ClockForm />);
    const port = (await within(await screen.findByRole("form", { name: "Clock" })).findByLabelText("Clock input")) as HTMLSelectElement;
    expect(Array.from(port.options).map((o) => o.value)).toEqual(["clk", "rst", "data_in"]);
    expect(port.value).toBe("clk");
    expect((screen.getByLabelText("Period (ns)") as HTMLInputElement).value).toBe("10");
    expect(screen.getByText(/100 MHz/)).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Period (ns)"), { target: { value: "8" } });
    expect(screen.getByText(/125 MHz/)).toBeTruthy();
    const before = steps.mock.calls.length;
    await act(async () => fireEvent.click(save()));
    expect(clock.set).toHaveBeenCalledWith(ROOT, "clk", 8);
    expect(steps.mock.calls.length).toBeGreaterThan(before);
    // The form folds into one line with the saved clock.
    await waitFor(() => expect(screen.queryByRole("form", { name: "Clock" })).toBeNull());
    expect(screen.getByText(/· 8 ns \(125 MHz\)/)).toBeTruthy();
  });

  it("with a clock set: one line, Change opens the form filled in, Cancel closes it", async () => {
    onDisk = { clock_port: "rst", clock_period_ns: 20 };
    render(<ClockForm />);
    expect(await screen.findByText(/20 ns \(50 MHz\)/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Change" }));
    expect((within(form()).getByLabelText("Clock input") as HTMLSelectElement).value).toBe("rst");
    expect((within(form()).getByLabelText("Period (ns)") as HTMLInputElement).value).toBe("20");
    fireEvent.click(within(form()).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("form", { name: "Clock" })).toBeNull();
  });

  it("a period that is not above 0 cannot be saved; a refusal from core is shown and nothing changes", async () => {
    render(<ClockForm />);
    await screen.findByRole("form", { name: "Clock" });
    for (const bad of ["", "0", "-3", "abc"]) {
      fireEvent.change(screen.getByLabelText("Period (ns)"), { target: { value: bad } });
      expect(save().disabled).toBe(true);
    }
    fireEvent.change(screen.getByLabelText("Period (ns)"), { target: { value: "5" } });
    clock.set.mockRejectedValueOnce(new Error("indie.toml: broken"));
    await act(async () => fireEvent.click(save()));
    expect(within(form()).getByRole("alert").textContent).toContain("indie.toml: broken");
    expect(onDisk).toBeNull();
  });

  it("when the inputs could not be read the port is typed; Edit indie.toml opens the file", async () => {
    clock.info.mockResolvedValue({ top: "x", constraints: null, inputs: [] });
    const open = vi.spyOn(editor, "openFile").mockResolvedValue();
    render(<ClockForm />);
    const port = (await screen.findByLabelText("Clock input")) as HTMLInputElement;
    expect(port.tagName).toBe("INPUT");
    expect(save().disabled).toBe(true);
    fireEvent.change(port, { target: { value: "clk_i" } });
    expect(save().disabled).toBe(false);
    fireEvent.click(within(form()).getByRole("button", { name: "Edit indie.toml" }));
    expect(open).toHaveBeenCalledWith("indie.toml");
  });

  it("shows nothing when the project cannot be read (the flow's own error says why)", async () => {
    clock.info.mockRejectedValue(new Error("no indie.toml"));
    const { container } = render(<ClockForm />);
    await act(async () => undefined);
    expect(container.innerHTML).toBe("");
  });

  it("parses what core sends and refuses the wrong shape", () => {
    expect(parseClockInfo({ top: "t", constraints: { clock_port: "clk", clock_period_ns: 10, io_delay_fraction: 0.2 }, inputs: ["clk", 3] })).toEqual({
      top: "t",
      constraints: { clock_port: "clk", clock_period_ns: 10 },
      inputs: ["clk"],
    });
    expect(parseClockInfo({ top: "t", constraints: null, inputs: [] }).constraints).toBeNull();
    expect(() => parseClockInfo({ top: "t" })).toThrow();
    expect(() => parseClockInfo({ top: "t", constraints: { clock_port: 1 }, inputs: [] })).toThrow();
  });

  it("has no axe violations", async () => {
    const { container } = render(<ClockForm />);
    await screen.findByRole("form", { name: "Clock" });
    const r = await axe.run(container, { rules: { "color-contrast": { enabled: false } } });
    expect(r.violations.map((v) => v.id)).toEqual([]);
  });
});
