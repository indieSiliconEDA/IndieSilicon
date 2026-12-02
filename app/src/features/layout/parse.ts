// Checks what Rust sends before the page trusts it (the shapes are in types.ts).

import type { LayoutStatus, NamedBox, OpenPayload, PathShown, Picked, Polled, Rect, Shown } from "./types.ts";

type Obj = Record<string, unknown>;

function obj(v: unknown, what: string): Obj {
  if (typeof v !== "object" || v === null || Array.isArray(v)) throw new Error(`layout: ${what} is not an object`);
  return v as Obj;
}

function rect(v: unknown, what: string): Rect {
  if (!Array.isArray(v) || v.length !== 4 || !v.every((n) => typeof n === "number" && Number.isFinite(n))) {
    throw new Error(`layout: ${what} is not a box`);
  }
  return v as Rect;
}

const str = (v: unknown, what: string): string => {
  if (typeof v !== "string") throw new Error(`layout: ${what} is not a string`);
  return v;
};
const optStr = (v: unknown, what: string): string | null => (v === null || v === undefined ? null : str(v, what));
const bool = (v: unknown, what: string): boolean => {
  if (typeof v !== "boolean") throw new Error(`layout: ${what} is not a boolean`);
  return v;
};

export function parseOpen(v: unknown): OpenPayload {
  const o = obj(v, "open response");
  const opened = obj(o["opened"], "opened");
  return {
    reused: bool(opened["reused"], "reused"),
    top_cell: str(obj(opened["info"], "info")["top_cell"], "top_cell"),
    run_dir: str(o["run_dir"], "run_dir"),
    lyp: optStr(o["lyp"], "lyp"),
    lyp_note: optStr(o["lyp_note"], "lyp_note"),
    has_markers: bool(o["has_markers"], "has_markers"),
  };
}

export function parseShown(v: unknown): Shown {
  const o = obj(v, "shown");
  if (o["by"] !== "marker" && o["by"] !== "box") throw new Error("layout: unknown way of showing");
  return { by: o["by"], area: rect(o["area"], "area"), viewport: rect(o["viewport"], "viewport"), note: optStr(o["note"], "note") };
}

export function parsePath(v: unknown): PathShown {
  const o = obj(v, "path response");
  if (!Array.isArray(o["boxes"]) || !Array.isArray(o["missing"])) throw new Error("layout: boxes or missing is not a list");
  return {
    shown: parseShown(o["shown"]),
    boxes: o["boxes"].map((b): NamedBox => {
      const x = obj(b, "box");
      return { instance: str(x["instance"], "instance"), master: str(x["master"], "master"), bbox: rect(x["bbox"], "bbox") };
    }),
    missing: o["missing"].map((m) => str(m, "missing name")),
  };
}

export function parsePolled(v: unknown): Polled {
  const o = obj(v, "events");
  if (!Array.isArray(o["selections"])) throw new Error("layout: selections is not a list");
  return {
    closed: bool(o["closed"], "closed"),
    selections: o["selections"].map((s): Picked => {
      const x = obj(s, "selection");
      if (typeof x["count"] !== "number") throw new Error("layout: selection has no count");
      return {
        count: x["count"],
        cell: optStr(x["cell"], "cell"),
        layer: optStr(x["layer"], "layer"),
        layer_name: optStr(x["layer_name"], "layer_name"),
        area: x["area"] == null ? null : rect(x["area"], "area"),
        instance: optStr(x["instance"], "instance"),
        master: optStr(x["master"], "master"),
        source: optStr(x["source"], "source"),
      };
    }),
  };
}

export function parseStatus(v: unknown): LayoutStatus {
  const o = obj(v, "status");
  return {
    open: bool(o["open"], "open"),
    run_dir: optStr(o["run_dir"], "run_dir"),
    gds: optStr(o["gds"], "gds"),
    has_lyp: bool(o["has_lyp"], "has_lyp"),
    has_instances: bool(o["has_instances"], "has_instances"),
  };
}
