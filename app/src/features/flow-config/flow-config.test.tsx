// The config editor against a fake bridge and a real subset of LibreLane's variables (fixtures/info.json
// is `indie --json flow vars` filtered to seven variables). What Rust does with the text (comment
// preserving edits, type checks, rerun point) is covered by the Rust tests in
// crates/indie-flow/src/variables.rs; here: parsing, the form, the markers, saving and the Raw tab.

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ShapeError, setApi } from "../../ipc/index.ts";
import type { IndieApi } from "../../ipc/index.ts";
import { projectStore } from "../project/api.ts";
import { configStore, diffConfig, loadConfig, resetConfig } from "./api.ts";
import { setConfigBridge } from "./bridge.ts";
import type { ConfigBridge } from "./bridge.ts";
import { FlowConfigTab } from "./FlowConfigTab.tsx";
import { parseText } from "./fieldtype.ts";
import { parseInfo, parseType } from "./parse.ts";
import type { ConfigInfo, ConfigView } from "./types.ts";

const fixture = import.meta.glob("./fixtures/info.json", { eager: true, import: "default" })["./fixtures/info.json"];
const info = (): ConfigInfo => parseInfo(structuredClone(fixture));

let file = "";
let fileConfig: Record<string, unknown> = {};
const writeFile = vi.fn(async (_path: string, text: string) => {
  file = text;
  fileConfig = JSON.parse(text.split("\n").find((l) => l.startsWith("#json "))!.slice(6));
});

const bridge: ConfigBridge = {
  vars: async () => info(),
  async check(_engine, text) {
    if (text.includes("BROKEN")) throw new Error("TOML parse error at line 1, column 8");
    return { text, config: fileConfig, issues: [], invalidation: null };
  },
  async edit(_engine, _text, set, unset): Promise<ConfigView> {
    const config = { ...fileConfig, ...set };
    for (const k of unset) delete config[k];
    const i = info();
    const steps = [...Object.keys(set), ...unset].map((n) => i.steps.indexOf(i.variables.find((v) => v.name === n)!.first_step));
    const at = Math.min(...steps);
    return {
      text: `# kept comment\n#json ${JSON.stringify(config)}\n`,
      config,
      issues: [],
      invalidation: { from: i.steps[at]!, rerun: i.steps.length - at, total: i.steps.length, caused_by: Object.keys(set)[0] ?? unset[0]! },
    };
  },
};

const fakeApi = { readFile: async () => file, writeFile } as unknown as IndieApi;

beforeEach(() => {
  fileConfig = { FP_CORE_UTIL: 40 };
  file = `# kept comment\n#json ${JSON.stringify(fileConfig)}\n`;
  writeFile.mockClear();
  setApi(fakeApi);
  setConfigBridge(bridge);
  projectStore.set({ info: { name: "t", root: "/p", top: "top", backends: [] }, tree: [], loading: false, error: null });
});
afterEach(() => {
  cleanup();
  resetConfig();
  projectStore.set({ info: null, tree: [], loading: false, error: null });
});

async function open() {
  render(<FlowConfigTab />);
  await screen.findByText("Floorplan", { exact: false });
}

describe("parsing", () => {
  it("reads the real variable metadata and rejects an unknown type", () => {
    const i = info();
    expect(i.variables.find((v) => v.name === "FP_SIZING")!.type).toEqual({ enum: ["absolute", "relative"] });
    expect(i.variables.find((v) => v.name === "DIE_AREA")!.type).toEqual({ optional: { tuple: ["number", "number", "number", "number"] } });
    expect(() => parseType("float", "t")).toThrow(ShapeError);
    expect(() => parseInfo({ ...(fixture as object), engine: "openlane" })).toThrow(/engine/);
  });

  it("parses typed text and says what is wrong", () => {
    expect(parseText("int", "25")).toEqual({ value: 25 });
    expect(parseText("int", "2.5")).toEqual({ error: "Needs a whole number" });
    expect(parseText("number", "abc")).toEqual({ error: "Not a number" });
    expect(parseText("number", "")).toEqual({ value: undefined });
    expect(parseText({ tuple: ["number"] }, "[0, 1]")).toEqual({ value: [0, 1] });
    expect(parseText({ tuple: ["number"] }, "[0,")).toHaveProperty("error");
  });

  it("diffs the working copy against the file", () => {
    expect(diffConfig({ A: 1, B: 2, C: 3 }, { A: 1, B: 5, D: 4 })).toEqual({ set: { B: 5, D: 4 }, unset: ["C"] });
  });
});

describe("the form", () => {
  it("groups by stage, shows defaults and marks what differs from the default", async () => {
    await open();
    const floorplan = screen.getByRole("region", { name: "Floorplan" });
    expect(within(floorplan).getByText("default: 50")).toBeTruthy();
    // FP_CORE_UTIL = 40 in indie.toml, default 50: marked; FP_SIZING is not set: not marked.
    const util = screen.getByLabelText("FP_CORE_UTIL").closest(".fc-field")!;
    expect(util.getAttribute("data-changed")).toBe("true");
    expect(screen.getByLabelText("FP_SIZING").closest(".fc-field")!.getAttribute("data-changed")).toBe("false");
    expect((screen.getByLabelText("FP_CORE_UTIL") as HTMLInputElement).value).toBe("40");
    // sections come in flow order
    const names = screen.getAllByRole("region").map((r) => r.getAttribute("aria-label"));
    expect(names).toEqual(["General", "Floorplan", "Placement", "CTS"]);
  });

  it("uses type-aware inputs and a description on request", async () => {
    await open();
    expect((screen.getByLabelText("RUN_CTS") as HTMLInputElement).type).toBe("checkbox");
    expect((screen.getByLabelText("RUN_CTS") as HTMLInputElement).checked).toBe(true);
    expect(screen.getByLabelText("FP_SIZING").tagName).toBe("SELECT");
    expect(screen.queryByText(/core utilization percentage/i)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "About FP_CORE_UTIL" }));
    expect(screen.getByText(/core utilization percentage/i)).toBeTruthy();
  });

  it("resets one field to its default", async () => {
    await open();
    const reset = screen.getByRole("button", { name: "Reset FP_CORE_UTIL to its default" });
    fireEvent.click(reset);
    expect(screen.getByLabelText("FP_CORE_UTIL").closest(".fc-field")!.getAttribute("data-changed")).toBe("false");
    expect((screen.getByLabelText("FP_CORE_UTIL") as HTMLInputElement).value).toBe("");
    expect(screen.getByText("Unsaved changes")).toBeTruthy();
    expect((reset as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Discard" }));
    expect((screen.getByLabelText("FP_CORE_UTIL") as HTMLInputElement).value).toBe("40");
  });

  it("does not take a value of the wrong type", async () => {
    await open();
    const cluster = screen.getByLabelText("CTS_SINK_CLUSTERING_SIZE");
    fireEvent.change(cluster, { target: { value: "2.5" } });
    expect(screen.getByRole("alert").textContent).toBe("Needs a whole number");
    expect(configStore.get().values["CTS_SINK_CLUSTERING_SIZE"]).toBeUndefined();
    fireEvent.change(cluster, { target: { value: "25" } });
    expect(configStore.get().values["CTS_SINK_CLUSTERING_SIZE"]).toBe(25);
  });

  it("filters by name and description", async () => {
    await open();
    fireEvent.change(screen.getByLabelText("Filter variables"), { target: { value: "density" } });
    expect(screen.queryByLabelText("FP_CORE_UTIL")).toBeNull();
    expect(screen.getByLabelText("PL_TARGET_DENSITY_PCT")).toBeTruthy();
  });
});

describe("saving", () => {
  it("says which steps a change invalidates, writes through the file command and offers the rerun", async () => {
    await open();
    fireEvent.change(screen.getByLabelText("PL_TARGET_DENSITY_PCT"), { target: { value: "60" } });
    await waitFor(() => expect(screen.getByText(/reruns the flow from/i).textContent).toContain("GlobalPlacementSkipIO"));
    expect(screen.getByText(/reruns the flow from/i).textContent).toContain("of 80 steps");
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
    });
    await waitFor(() => expect(writeFile).toHaveBeenCalledTimes(1));
    expect(writeFile.mock.calls[0]![0]).toBe("indie.toml");
    expect(file).toContain("# kept comment");
    expect(fileConfig).toEqual({ FP_CORE_UTIL: 40, PL_TARGET_DENSITY_PCT: 60 });
    expect(await screen.findByRole("button", { name: "Rerun from GlobalPlacementSkipIO" })).toBeTruthy();
    expect(configStore.get().saved["PL_TARGET_DENSITY_PCT"]).toBe(60);
  });
});

describe("the Raw tab", () => {
  it("starts from the file, validates TOML and refuses to save a broken one", async () => {
    await open();
    fireEvent.click(screen.getByRole("tab", { name: "Raw" }));
    const area = screen.getByLabelText("indie.toml") as HTMLTextAreaElement;
    expect(area.value).toBe(file);
    fireEvent.change(area, { target: { value: "BROKEN [" } });
    expect((await screen.findByRole("alert")).textContent).toContain("TOML parse error at line 1");
    expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(area, { target: { value: `${file}# more\n` } });
    expect(await screen.findByText("TOML is valid.")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("shows the form's pending changes in the text", async () => {
    await open();
    fireEvent.change(screen.getByLabelText("PL_TARGET_DENSITY_PCT"), { target: { value: "60" } });
    await waitFor(() => expect(configStore.get().preview).not.toBeNull());
    fireEvent.click(screen.getByRole("tab", { name: "Raw" }));
    expect((screen.getByLabelText("indie.toml") as HTMLTextAreaElement).value).toContain("PL_TARGET_DENSITY_PCT");
  });
});

it("tells a project-less window to open a project", async () => {
  projectStore.set({ info: null, tree: [], loading: false, error: null });
  await loadConfig();
  render(<FlowConfigTab />);
  expect(screen.getByText(/open a project/i)).toBeTruthy();
});

describe("the states of the config tab", () => {
  it("says it is reading the settings while the bridge answers", async () => {
    setConfigBridge({ ...bridge, vars: () => new Promise<ConfigInfo>(() => undefined) });
    render(<FlowConfigTab />);
    expect(await screen.findByText("Reading the flow settings")).toBeTruthy();
  });

  it("explains a read failure in words and loads again on the button", async () => {
    const vars = vi.fn(async () => {
      if (vars.mock.calls.length === 1) throw new Error("indie.toml: bad table");
      return info();
    });
    setConfigBridge({ ...bridge, vars });
    render(<FlowConfigTab />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("bad table");
    fireEvent.click(within(alert).getByRole("button", { name: "Try again" }));
    await screen.findByText("Floorplan", { exact: false });
    expect(vars).toHaveBeenCalledTimes(2);
  });

  it("offers to clear a filter that matches nothing", async () => {
    await open();
    fireEvent.change(screen.getByLabelText("Filter variables"), { target: { value: "zzzz" } });
    expect(screen.getByText("No variables match")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Clear the filter" }));
    expect(screen.getByLabelText("FP_CORE_UTIL")).toBeTruthy();
  });

  it("marks a changed field with a word, not only the edge colour", async () => {
    await open();
    const field = screen.getByLabelText("FP_CORE_UTIL").closest(".fc-field")!;
    expect(within(field as HTMLElement).getByText("changed")).toBeTruthy();
  });
});
