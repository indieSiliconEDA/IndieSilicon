// The pure logic of the viewer against real Yosys output (fixtures): names, the size guard, the
// hierarchy, the netlist given to netlistsvg, and both directions of cross-probing.

import { describe, expect, it } from "vitest";

import { ShapeError } from "../../ipc/index.ts";
import {
  AUTO_RENDER_LIMIT,
  HARD_RENDER_LIMIT,
  defaultModule,
  displayModuleName,
  fileMatcher,
  findModule,
  guardModule,
  hierarchy,
  itemsAtLine,
  lookupItem,
  modulePath,
  moduleNetlist,
  placeOf,
  searchModule,
  sourceOf,
  totalCells,
} from "./model.ts";
import { parseData, parseGenerated, parseIndex } from "./parse.ts";
import { counterData, generatedFixture, rawIndex, wrapData } from "./testData.ts";
import type { CellInfo, ModuleInfo } from "./types.ts";

const PARAMOD = "$paramod\\counter\\WIDTH=s32'00000000000000000000000000001000";

describe("names", () => {
  it("makes Yosys' parametrised module names readable", () => {
    expect(displayModuleName(PARAMOD)).toBe("counter (WIDTH=8)");
    expect(displayModuleName("$paramod\\fifo\\W=s32'00000000000000000000000000010000\\D=s32'00000000000000000000000000000100")).toBe("fifo (W=16, D=4)");
    expect(displayModuleName("$paramod$1f2e3d\\ram\\AW=32'00000000000000000000000000001010")).toBe("ram (AW=10)");
    expect(displayModuleName("$abstract\\counter")).toBe("counter");
  });

  it("leaves ordinary names alone", () => {
    expect(displayModuleName("counter")).toBe("counter");
    expect(displayModuleName("\\escaped")).toBe("escaped");
    expect(displayModuleName("$paramod\\x\\FLAG=1'1")).toBe("x (FLAG=1)");
    expect(displayModuleName("$paramod\\x\\NAME=hello")).toBe("x (NAME=hello)");
  });

  it("picks the top module first", () => {
    expect(defaultModule(rawIndex("counter"))).toBe("counter");
    expect(defaultModule(rawIndex("wrap"))).toBe("wrap");
    expect(defaultModule({ top: null, modules: [] })).toBeNull();
  });
});

function fakeModule(cells: number, over: Partial<ModuleInfo> = {}): ModuleInfo {
  const list: CellInfo[] = Array.from({ length: cells }, (_, i) => ({ name: `c${i}`, type: "$and", instance_of: null, src: [] }));
  return { name: "m", is_top: true, blackbox: false, src: [], cells: list, ports: [], nets: [], ...over };
}

describe("size guard", () => {
  it("draws small modules, asks for medium ones and refuses huge ones", () => {
    expect(guardModule(fakeModule(10), false).kind).toBe("render");
    expect(guardModule(fakeModule(AUTO_RENDER_LIMIT), false).kind).toBe("render");
    expect(guardModule(fakeModule(AUTO_RENDER_LIMIT + 1), false)).toEqual({ kind: "confirm", cells: AUTO_RENDER_LIMIT + 1 });
    expect(guardModule(fakeModule(AUTO_RENDER_LIMIT + 1), true).kind).toBe("render");
    expect(guardModule(fakeModule(HARD_RENDER_LIMIT + 1), true).kind).toBe("refuse");
  });

  it("has nothing to draw for a black box", () => {
    expect(guardModule(fakeModule(0), false).kind).toBe("empty");
    expect(guardModule(fakeModule(5, { blackbox: true }), false).kind).toBe("empty");
  });
});

describe("hierarchy", () => {
  it("lists the instances below the top with their modules and sizes", () => {
    const tree = hierarchy(wrapData().index, "wrap")!;
    expect(tree.module).toBe("wrap");
    expect(tree.instance).toBeNull();
    expect(tree.children).toHaveLength(1);
    const child = tree.children[0]!;
    expect(child.instance).toBe("u_cnt");
    expect(child.module).toBe(PARAMOD);
    expect(child.cells).toBe(4);
    expect(totalCells(tree)).toBe(5);
  });

  it("stops at a recursive module", () => {
    const loop = fakeModule(1, { name: "a" });
    loop.cells[0] = { name: "self", type: "a", instance_of: "a", src: [] };
    const tree = hierarchy({ top: "a", modules: [loop] }, "a")!;
    expect(tree.children[0]!.cyclic).toBe(true);
    expect(tree.children[0]!.children).toEqual([]);
  });

  it("finds the chain of modules down to one", () => {
    const idx = wrapData().index;
    expect(modulePath(idx, "wrap", PARAMOD)).toEqual(["wrap", PARAMOD]);
    expect(modulePath(idx, PARAMOD, "wrap")).toBeNull();
    expect(modulePath(idx, "wrap", "wrap")).toEqual(["wrap"]);
  });
});

describe("moduleNetlist", () => {
  it("keeps one module and marks it as the top", () => {
    const data = wrapData();
    const n = moduleNetlist(data, PARAMOD);
    expect(Object.keys(n.modules)).toEqual([PARAMOD]);
    expect(Number(n.modules[PARAMOD]!.attributes!["top"])).toBe(1);
    // The input is untouched.
    expect(Number(data.netlist.modules["wrap"]!.attributes!["top"])).toBe(1);
    expect(data.netlist.modules[PARAMOD]!.attributes!["top"]).toBeUndefined();
  });

  it("gives instances the readable module name as their type", () => {
    const data = wrapData();
    const n = moduleNetlist(data, "wrap");
    expect(n.modules["wrap"]!.cells!["u_cnt"]!.type).toBe("counter (WIDTH=8)");
    expect(data.netlist.modules["wrap"]!.cells!["u_cnt"]!.type).toBe(PARAMOD);
  });

  it("rejects an unknown module", () => {
    expect(() => moduleNetlist(counterData(), "nope")).toThrow(/not in the netlist/);
  });
});

describe("cell to source", () => {
  it("points the adder at the line of `count + 1`", () => {
    const m = findModule(counterData().index, "counter")!;
    const add = m.cells.find((c) => c.type === "$add")!;
    expect(sourceOf(m, add.name)).toMatchObject({ file: "rtl/counter.v", line: 15, column: 22 });
    expect(placeOf("C:/proj", sourceOf(m, add.name)!)).toEqual({ path: "C:/proj/rtl/counter.v", line: 15, column: 22 });
  });

  it("points a port at its declaration, and a constant nowhere", () => {
    const m = findModule(counterData().index, "counter")!;
    expect(sourceOf(m, "clk")).toMatchObject({ line: 6 });
    expect(lookupItem(m, "clk")).toBeDefined();
    expect(sourceOf(m, "00000000")).toBeUndefined();
  });

  it("points an instance at its line in the parent", () => {
    const m = findModule(wrapData().index, "wrap")!;
    expect(sourceOf(m, "u_cnt")).toMatchObject({ file: "rtl/wrap.v", line: 7 });
  });
});

describe("source line to cells", () => {
  const m = () => findModule(counterData().index, "counter")!;
  const same = fileMatcher("/proj", "/proj/rtl/counter.v");
  const nameOf = (n: string) => m().cells.find((c) => c.name === n)!.type;

  it("an assignment line gives the cell made from it", () => {
    const names = itemsAtLine(m(), 15, same);
    expect(names.map(nameOf)).toEqual(["$add"]);
  });

  it("the `if` line gives the mux of that `if`", () => {
    const names = itemsAtLine(m(), 12, same);
    expect(names.map(nameOf)).toEqual(["$mux"]);
  });

  it("a line inside a construct gives the smallest construct around it", () => {
    // Line 13 (`count <= 0`) starts no cell; the reset mux (12-15) is tighter than the register (11-16).
    expect(itemsAtLine(m(), 13, same).map(nameOf)).toEqual(["$mux"]);
  });

  it("a port declaration gives the port", () => {
    expect(itemsAtLine(m(), 6, same)).toEqual(["clk"]);
  });

  it("gives nothing for a line without hardware, or for another file", () => {
    expect(itemsAtLine(m(), 1, same)).toEqual([]);
    expect(itemsAtLine(m(), 15, fileMatcher("/proj", "/proj/rtl/other.v"))).toEqual([]);
  });

  it("matches files across slash styles and drive-letter case", () => {
    expect(fileMatcher("C:\\proj", "c:/proj/rtl/counter.v")("rtl/counter.v")).toBe(true);
    expect(fileMatcher("C:\\proj", "C:\\proj\\rtl\\counter.v")("C:/proj/rtl/counter.v")).toBe(true);
    expect(fileMatcher("C:/proj", "C:/proj/rtl/a.v")("rtl/b.v")).toBe(false);
  });
});

describe("search", () => {
  const m = () => findModule(counterData().index, "counter")!;

  it("finds cells by type and by name, ports and nets", () => {
    const byType = searchModule(m(), "add");
    expect(byType.some((h) => h.kind === "cell" && h.detail === "$add")).toBe(true);
    const clk = searchModule(m(), "CLK");
    expect(clk[0]).toMatchObject({ kind: "port", name: "clk" });
  });

  it("does not list a port twice as a net", () => {
    const hits = searchModule(m(), "count");
    expect(hits.filter((h) => h.name === "count")).toHaveLength(1);
  });

  it("returns nothing for an empty query and respects the limit", () => {
    expect(searchModule(m(), "  ")).toEqual([]);
    expect(searchModule(m(), "$", 2)).toHaveLength(2);
  });

  it("matches an instance by its module name", () => {
    const hits = searchModule(findModule(wrapData().index, "wrap")!, "WIDTH");
    expect(hits).toEqual([{ kind: "cell", name: "u_cnt", detail: "counter (WIDTH=8)" }]);
  });
});

describe("parsing what Rust sends", () => {
  it("accepts the fixtures and names the field when the shape drifts", () => {
    const idx = JSON.parse(JSON.stringify(rawIndex("counter")));
    expect(() => parseIndex(idx)).not.toThrow();
    idx.modules[0].cells[0].src[0].line = "12";
    expect(() => parseIndex(idx)).toThrow(ShapeError);
    expect(() => parseIndex(idx)).toThrow(/modules\[0\]\.cells\[0\]\.src\[0\]\.line/);
    expect(() => parseData({ index: rawIndex("counter"), netlist: [] })).toThrow(/netlist/);
    expect(() => parseData({ index: rawIndex("counter"), netlist: { modules: 3 } })).toThrow(/netlist\.modules/);
  });

  it("parses the whole generate response written by the Rust test", () => {
    const g = parseGenerated(generatedFixture());
    expect(g.record.op).toBe("schematic");
    expect(g.data?.index.top).toBe("counter");
    expect(g.data?.index).toEqual(rawIndex("counter"));
    const none = { ...(generatedFixture() as object), data: null };
    expect(parseGenerated(none).data).toBeNull();
    expect(() => parseGenerated({ ...(generatedFixture() as object), record: 5 })).toThrow(/record/i);
  });
});
