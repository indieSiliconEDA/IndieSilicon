// Runtime validation of what Rust sends, in the style of `ipc/parse.ts`: a drifted shape fails
// loudly with the path of the offending field.

import { ShapeError } from "../../ipc/index.ts";
import type { BuildRecord, Built, Connections, FindResult, IndexStatus, Link, SignalHit, SrcRef } from "./types.ts";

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

function optStr(o: Obj, key: string, where: string): string | undefined {
  const v = o[key];
  if (v === undefined || v === null) return undefined;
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

function arr(v: unknown, where: string): unknown[] {
  if (!Array.isArray(v)) throw new ShapeError(where, "an array", v);
  return v;
}

export function parseSrc(v: unknown, where = "src"): SrcRef {
  const o = obj(v, where);
  return {
    file: str(o, "file", where),
    line: num(o, "line", where),
    column: num(o, "column", where),
    end_line: num(o, "end_line", where),
    end_column: num(o, "end_column", where),
  };
}

export function parseHit(v: unknown, where = "hit"): SignalHit {
  const o = obj(v, where);
  return {
    path: str(o, "path", where),
    name: str(o, "name", where),
    instance: str(o, "instance", where),
    module: str(o, "module", where),
    kind: str(o, "kind", where),
    direction: optStr(o, "direction", where) ?? null,
    type: str(o, "type", where),
    decl: parseSrc(o["decl"], `${where}.decl`),
  };
}

export function parseHits(v: unknown, where = "hits"): SignalHit[] {
  return arr(v, where).map((h, i) => parseHit(h, `${where}[${i}]`));
}

export function parseFindResult(v: unknown): FindResult {
  const o = obj(v, "find");
  return { hits: parseHits(o["hits"], "find.hits"), scoped: bool(o, "scoped", "find") };
}

function parseLink(v: unknown, where: string): Link {
  const o = obj(v, where);
  const scope = optStr(o, "scope", where);
  const via = optStr(o, "via", where);
  const text = optStr(o, "text", where);
  const related = o["related"] === undefined ? [] : arr(o["related"], `${where}.related`).map((x, i) => {
    if (typeof x !== "string") throw new ShapeError(`${where}.related[${i}]`, "a string", x);
    return x;
  });
  return {
    at: parseSrc(o["at"], `${where}.at`),
    kind: str(o, "kind", where),
    ...(scope ? { scope } : {}),
    ...(via ? { via } : {}),
    related,
    ...(text !== undefined ? { text } : {}),
  };
}

export function parseConnections(v: unknown): Connections | null {
  if (v === null) return null;
  const o = obj(v, "connections");
  return {
    signal: parseHit(o["signal"], "connections.signal"),
    drivers: arr(o["drivers"], "connections.drivers").map((l, i) => parseLink(l, `connections.drivers[${i}]`)),
    loads: arr(o["loads"], "connections.loads").map((l, i) => parseLink(l, `connections.loads[${i}]`)),
  };
}

export function parseStatus(v: unknown, where = "status"): IndexStatus {
  const o = obj(v, where);
  return {
    available: bool(o, "available", where),
    stale: bool(o, "stale", where),
    newer_failure: optStr(o, "newer_failure", where) ?? null,
    run_dir: optStr(o, "run_dir", where) ?? null,
    tops: arr(o["tops"], `${where}.tops`).map(String),
    instances: num(o, "instances", where),
    signals: num(o, "signals", where),
  };
}

function parseRecord(v: unknown): BuildRecord | null {
  if (v === null || v === undefined) return null;
  const o = obj(v, "built.record");
  return {
    ok: bool(o, "ok", "built.record"),
    summary: str(o, "summary", "built.record"),
    diagnostics: arr(o["diagnostics"] ?? [], "built.record.diagnostics").map((d, i) => {
      const x = obj(d, `built.record.diagnostics[${i}]`);
      const file = optStr(x, "file", "diagnostic");
      return {
        severity: str(x, "severity", "diagnostic"),
        message: str(x, "message", "diagnostic"),
        ...(file ? { file } : {}),
        ...(typeof x["line"] === "number" ? { line: x["line"] } : {}),
      };
    }),
  };
}

export function parseBuilt(v: unknown): Built {
  const o = obj(v, "built");
  return { status: parseStatus(o["status"], "built.status"), record: parseRecord(o["record"]) };
}
