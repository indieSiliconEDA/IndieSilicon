// Runtime validation of what Rust sends to the schematic viewer, in the style of `ipc/parse.ts`:
// a drifted shape fails loudly with the path of the offending field. The Yosys netlist itself is
// not validated beyond `modules` being an object: netlistsvg has its own checks.

import { ShapeError, parseRunRecord } from "../../ipc/index.ts";
import type { CellInfo, Generated, ModuleInfo, NetInfo, PortInfo, SchematicData, SchematicIndex, SrcRef, YosysNetlist } from "./types.ts";

type Obj = Record<string, unknown>;

function obj(v: unknown, where: string): Obj {
  if (typeof v !== "object" || v === null || Array.isArray(v)) throw new ShapeError(where, "an object", v);
  return v as Obj;
}

function str(o: Obj, key: string, where: string): string {
  const v = o[key];
  if (typeof v !== "string") throw new ShapeError(`${where}.${key}`, "a string", v);
  return v;
}

function num(o: Obj, key: string, where: string): number {
  const v = o[key];
  if (typeof v !== "number") throw new ShapeError(`${where}.${key}`, "a number", v);
  return v;
}

function bool(o: Obj, key: string, where: string): boolean {
  const v = o[key];
  if (typeof v !== "boolean") throw new ShapeError(`${where}.${key}`, "a boolean", v);
  return v;
}

function list<T>(o: Obj, key: string, where: string, item: (x: unknown, w: string) => T): T[] {
  const v = o[key];
  if (!Array.isArray(v)) throw new ShapeError(`${where}.${key}`, "an array", v);
  return v.map((x, i) => item(x, `${where}.${key}[${i}]`));
}

function parseSrc(v: unknown, where: string): SrcRef {
  const o = obj(v, where);
  return {
    file: str(o, "file", where),
    line: num(o, "line", where),
    column: num(o, "column", where),
    end_line: num(o, "end_line", where),
    end_column: num(o, "end_column", where),
  };
}

function parseCell(v: unknown, where: string): CellInfo {
  const o = obj(v, where);
  const inst = o["instance_of"];
  if (inst !== null && typeof inst !== "string") throw new ShapeError(`${where}.instance_of`, "a string or null", inst);
  return { name: str(o, "name", where), type: str(o, "type", where), instance_of: inst, src: list(o, "src", where, parseSrc) };
}

function parsePort(v: unknown, where: string): PortInfo {
  const o = obj(v, where);
  return { name: str(o, "name", where), direction: str(o, "direction", where), width: num(o, "width", where), src: list(o, "src", where, parseSrc) };
}

function parseNet(v: unknown, where: string): NetInfo {
  const o = obj(v, where);
  return {
    name: str(o, "name", where),
    bits: list(o, "bits", where, (x, w) => {
      if (typeof x !== "number") throw new ShapeError(w, "a number", x);
      return x;
    }),
    src: list(o, "src", where, parseSrc),
  };
}

function parseModule(v: unknown, where: string): ModuleInfo {
  const o = obj(v, where);
  return {
    name: str(o, "name", where),
    is_top: bool(o, "is_top", where),
    blackbox: bool(o, "blackbox", where),
    src: list(o, "src", where, parseSrc),
    cells: list(o, "cells", where, parseCell),
    ports: list(o, "ports", where, parsePort),
    nets: list(o, "nets", where, parseNet),
  };
}

export function parseIndex(v: unknown, where = "SchematicIndex"): SchematicIndex {
  const o = obj(v, where);
  const top = o["top"];
  if (top !== null && typeof top !== "string") throw new ShapeError(`${where}.top`, "a string or null", top);
  return { top, modules: list(o, "modules", where, parseModule) };
}

export function parseData(v: unknown, where = "SchematicData"): SchematicData {
  const o = obj(v, where);
  const netlist = obj(o["netlist"], `${where}.netlist`);
  obj(netlist["modules"], `${where}.netlist.modules`);
  return { index: parseIndex(o["index"], `${where}.index`), netlist: netlist as unknown as YosysNetlist };
}

export function parseGenerated(v: unknown): Generated {
  const o = obj(v, "Generated");
  const data = o["data"];
  return { record: parseRunRecord(o["record"]), data: data === null || data === undefined ? null : parseData(data, "Generated.data") };
}
