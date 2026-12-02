// Validators for what crosses the Tauri boundary (see ipc/parse.ts for why).

import { ShapeError } from "../../ipc/index.ts";
import type { ConfigInfo, ConfigView, Invalidation, Issue, VarSpec, VarType } from "./types.ts";

type Obj = Record<string, unknown>;

function obj(v: unknown, where: string): Obj {
  if (typeof v !== "object" || v === null || Array.isArray(v)) throw new ShapeError(where, "object", v);
  return v as Obj;
}
function arr(v: unknown, where: string): unknown[] {
  if (!Array.isArray(v)) throw new ShapeError(where, "array", v);
  return v;
}
function str(o: Obj, k: string, where: string): string {
  const v = o[k];
  if (typeof v !== "string") throw new ShapeError(`${where}.${k}`, "string", v);
  return v;
}
function bool(o: Obj, k: string, where: string): boolean {
  const v = o[k];
  if (typeof v !== "boolean") throw new ShapeError(`${where}.${k}`, "boolean", v);
  return v;
}
function strOrNull(o: Obj, k: string, where: string): string | null {
  const v = o[k];
  if (v === null || v === undefined) return null;
  if (typeof v !== "string") throw new ShapeError(`${where}.${k}`, "string or null", v);
  return v;
}
function strings(v: unknown, where: string): string[] {
  return arr(v, where).map((x, i) => {
    if (typeof x !== "string") throw new ShapeError(`${where}[${i}]`, "string", x);
    return x;
  });
}

const SCALARS = ["bool", "int", "number", "string", "path", "any"];

export function parseType(v: unknown, where: string): VarType {
  if (typeof v === "string") {
    if (!SCALARS.includes(v)) throw new ShapeError(where, SCALARS.join(" | "), v);
    return v as VarType;
  }
  const o = obj(v, where);
  const keys = Object.keys(o);
  if (keys.length !== 1) throw new ShapeError(where, "a type with one key", v);
  const key = keys[0]!;
  const inner = o[key];
  switch (key) {
    case "enum":
      return { enum: strings(inner, `${where}.enum`) };
    case "list":
      return { list: parseType(inner, `${where}.list`) };
    case "optional":
      return { optional: parseType(inner, `${where}.optional`) };
    case "tuple":
      return { tuple: arr(inner, `${where}.tuple`).map((t, i) => parseType(t, `${where}.tuple[${i}]`)) };
    case "dict":
      return { dict: arr(inner, `${where}.dict`).map((t, i) => parseType(t, `${where}.dict[${i}]`)) };
    case "union":
      return { union: arr(inner, `${where}.union`).map((t, i) => parseType(t, `${where}.union[${i}]`)) };
    case "object": {
      const fields: Record<string, VarType> = {};
      for (const [k, t] of Object.entries(obj(inner, `${where}.object`))) fields[k] = parseType(t, `${where}.object.${k}`);
      return { object: fields };
    }
    default:
      throw new ShapeError(where, "a known type", v);
  }
}

function parseVar(v: unknown, i: number): VarSpec {
  const where = `variables[${i}]`;
  const o = obj(v, where);
  return {
    name: str(o, "name", where),
    type: parseType(o["type"], `${where}.type`),
    default: o["default"] ?? null,
    description: str(o, "description", where),
    units: strOrNull(o, "units", where),
    deprecated_names: strings(o["deprecated_names"] ?? [], `${where}.deprecated_names`),
    stage: str(o, "stage", where),
    managed: bool(o, "managed", where),
    first_step: str(o, "first_step", where),
  };
}

export function parseInfo(v: unknown): ConfigInfo {
  const o = obj(v, "config info");
  const engine = str(o, "engine", "config info");
  if (engine !== "librelane" && engine !== "orfs") throw new ShapeError("config info.engine", "librelane | orfs", engine);
  return {
    engine,
    pdk: strOrNull(o, "pdk", "config info"),
    verified: bool(o, "verified", "config info"),
    note: strOrNull(o, "note", "config info"),
    steps: strings(o["steps"], "config info.steps"),
    variables: arr(o["variables"], "config info.variables").map(parseVar),
  };
}

function parseIssue(v: unknown, i: number): Issue {
  const where = `issues[${i}]`;
  const o = obj(v, where);
  const level = str(o, "level", where);
  if (level !== "error" && level !== "warning") throw new ShapeError(`${where}.level`, "error | warning", level);
  return { name: str(o, "name", where), level, message: str(o, "message", where) };
}

function parseInvalidation(v: unknown): Invalidation | null {
  if (v === null || v === undefined) return null;
  const o = obj(v, "invalidation");
  const n = (k: string) => {
    const x = o[k];
    if (typeof x !== "number") throw new ShapeError(`invalidation.${k}`, "number", x);
    return x;
  };
  return { from: str(o, "from", "invalidation"), rerun: n("rerun"), total: n("total"), caused_by: str(o, "caused_by", "invalidation") };
}

export function parseView(v: unknown): ConfigView {
  const o = obj(v, "config view");
  return {
    text: str(o, "text", "config view"),
    config: obj(o["config"], "config view.config"),
    issues: arr(o["issues"], "config view.issues").map(parseIssue),
    invalidation: parseInvalidation(o["invalidation"]),
  };
}
