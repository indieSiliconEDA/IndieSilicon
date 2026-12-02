// The real netlistsvg and elkjs on real Yosys netlists, in jsdom. This proves the render pipeline
// (own `render()` on netlistsvg's modules plus the bundled elkjs) works end to end; it cannot
// prove the Vite bundle works in a browser (see docs/status/5C-schematic.md).

import { describe, expect, it } from "vitest";

import { moduleNetlist } from "./model.ts";
import { prepareSvg, wiresOfNet } from "./svg.ts";
import { renderNetlistSvg } from "./render.ts";
import { counterData, wrapData } from "./testData.ts";

describe("render", () => {
  it("draws the counter with an adder, two muxes, a register and its ports", async () => {
    const data = counterData();
    const text = await renderNetlistSvg(moduleNetlist(data, "counter"));
    const p = prepareSvg(text);
    expect(p).not.toBeNull();
    const types = [...p!.cells.values()].map((g) => g.getAttribute("s:type"));
    expect(types.filter((t) => t === "add")).toHaveLength(1);
    expect(types.filter((t) => t === "mux")).toHaveLength(2);
    expect(types.filter((t) => t === "dff")).toHaveLength(1);
    // Ports are cells of the drawing, named like the Verilog ports.
    expect([...p!.cells.keys()]).toEqual(expect.arrayContaining(["clk", "rst", "en", "count"]));
    expect(p!.width).toBeGreaterThan(100);
    expect(p!.height).toBeGreaterThan(50);
  }, 30000);

  it("finds the wires of a named net", async () => {
    const data = counterData();
    const p = prepareSvg(await renderNetlistSvg(moduleNetlist(data, "counter")))!;
    const count = data.index.modules[0]!.nets.find((n) => n.name === "count")!;
    expect(wiresOfNet(p, count.bits).length).toBeGreaterThan(0);
    expect(wiresOfNet(p, [999999])).toHaveLength(0);
  }, 30000);

  it("draws a submodule instance as one labelled box", async () => {
    const data = wrapData();
    const p = prepareSvg(await renderNetlistSvg(moduleNetlist(data, "wrap")))!;
    const inst = p.cells.get("u_cnt");
    expect(inst).toBeDefined();
    expect(inst!.textContent).toContain("counter (WIDTH=8)");
  }, 30000);

  it("renders two modules one after the other", async () => {
    const data = wrapData();
    const names = data.index.modules.map((m) => m.name);
    const [a, b] = await Promise.all(names.map((n) => renderNetlistSvg(moduleNetlist(data, n))));
    expect(prepareSvg(a!)!.cells.size).toBeGreaterThan(0);
    expect(prepareSvg(b!)!.cells.size).toBeGreaterThan(0);
  }, 30000);
});
