// Runtime validation of what Rust sends to the Test Explorer, in the style of `ipc/parse.ts`:
// a drifted shape fails loudly with the path of the offending field.

import { ShapeError } from "../../ipc/index.ts";
import type { DiscoveredTest, ResultStatus, SimEntryInfo, TestResult, TestsListing } from "./types.ts";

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

function optStr(o: Obj, key: string, where: string): string | undefined {
  const v = o[key];
  if (v === undefined || v === null) return undefined;
  if (typeof v !== "string") throw new ShapeError(`${where}.${key}`, "a string", v);
  return v;
}

function optNum(o: Obj, key: string, where: string): number | undefined {
  const v = o[key];
  if (v === undefined || v === null) return undefined;
  if (typeof v !== "number") throw new ShapeError(`${where}.${key}`, "a number", v);
  return v;
}

function list<T>(v: unknown, where: string, item: (x: unknown, w: string) => T): T[] {
  if (!Array.isArray(v)) throw new ShapeError(where, "an array", v);
  return v.map((x, i) => item(x, `${where}[${i}]`));
}

export function parseDiscovered(v: unknown, where = "DiscoveredTest"): DiscoveredTest {
  const o = obj(v, where);
  return {
    module: str(o, "module", where),
    name: str(o, "name", where),
    file: str(o, "file", where),
    line: num(o, "line", where),
    skip: bool(o, "skip", where),
    expect_fail: bool(o, "expect_fail", where),
    parametrized: bool(o, "parametrized", where),
  };
}

function parseSimEntry(v: unknown, where: string): SimEntryInfo {
  const o = obj(v, where);
  return {
    top: str(o, "top", where),
    simulator: str(o, "simulator", where),
    testbench: list(o["testbench"], `${where}.testbench`, (x, w) => {
      if (typeof x !== "string") throw new ShapeError(w, "a string", x);
      return x;
    }),
    coverage: bool(o, "coverage", where),
  };
}

export function parseListing(v: unknown, where = "TestsListing"): TestsListing {
  const o = obj(v, where);
  let cocotb: TestsListing["cocotb"] = null;
  if (o["cocotb"] !== null && o["cocotb"] !== undefined) {
    const c = obj(o["cocotb"], `${where}.cocotb`);
    cocotb = {
      modules: list(c["modules"], `${where}.cocotb.modules`, (x, w) => {
        if (typeof x !== "string") throw new ShapeError(w, "a string", x);
        return x;
      }),
      tests: list(c["tests"], `${where}.cocotb.tests`, parseDiscovered),
    };
  }
  return {
    cocotb,
    cocotb_note: optStr(o, "cocotb_note", where) ?? null,
    sim: o["sim"] === null || o["sim"] === undefined ? null : parseSimEntry(o["sim"], `${where}.sim`),
  };
}

const STATUSES: readonly ResultStatus[] = ["pass", "fail", "skip", "error"];

export function parseResult(v: unknown, where = "TestResult"): TestResult {
  const o = obj(v, where);
  const status = str(o, "status", where);
  if (!(STATUSES as readonly string[]).includes(status)) throw new ShapeError(`${where}.status`, "pass | fail | skip | error", status);
  const result: TestResult = {
    module: str(o, "module", where),
    name: str(o, "name", where),
    status: status as ResultStatus,
    duration_s: num(o, "duration_s", where),
  };
  const message = optStr(o, "message", where);
  const traceback = optStr(o, "traceback", where);
  const file = optStr(o, "file", where);
  const line = optNum(o, "line", where);
  const simTime = optNum(o, "sim_time", where);
  const seed = optNum(o, "seed", where);
  if (message !== undefined) result.message = message;
  if (traceback !== undefined) result.traceback = traceback;
  if (file !== undefined) result.file = file;
  if (line !== undefined) result.line = line;
  if (simTime !== undefined) result.sim_time = simTime;
  if (seed !== undefined) result.seed = seed;
  return result;
}

/** `metrics.tests` of a `test` run record; an empty list when the run produced none. */
export function parseResults(metrics: Record<string, unknown>): TestResult[] {
  const raw = metrics["tests"];
  if (raw === undefined) return [];
  return list(raw, "metrics.tests", parseResult);
}
