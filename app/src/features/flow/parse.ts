// Validators for what crosses the Tauri boundary (see ipc/parse.ts for why): they throw a precise
// message the moment a payload has the wrong shape.

import { ShapeError, parseDiagnostic } from "../../ipc/index.ts";
import type {
  FlowEvent,
  FlowEventPayload,
  FlowInfo,
  FlowResult,
  Judgement,
  MetricDelta,
  Metrics,
  PdkClass,
  RunDiff,
  RunEntry,
  RunRef,
  RunStatus,
  StepInfo,
  StepState,
} from "./types.ts";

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
function num(o: Obj, k: string, where: string): number {
  const v = o[k];
  if (typeof v !== "number" || !Number.isFinite(v)) throw new ShapeError(`${where}.${k}`, "number", v);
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
function oneOf<T extends string>(o: Obj, k: string, allowed: readonly T[], where: string): T {
  const v = o[k];
  if (typeof v !== "string" || !allowed.includes(v as T)) throw new ShapeError(`${where}.${k}`, allowed.join(" | "), v);
  return v as T;
}

const STATES = ["pending", "running", "ok", "warn", "fail", "skipped"] as const satisfies readonly StepState[];
const STATUSES = ["ok", "failed", "cancelled", "incomplete", "corrupt"] as const satisfies readonly RunStatus[];
const JUDGEMENTS = ["improved", "regressed", "unchanged", "changed", "added", "removed"] as const satisfies readonly Judgement[];
const CLASSES = ["Fab", "FabExperimental", "Learning"] as const satisfies readonly PdkClass[];

export function parseStep(v: unknown, where = "StepInfo"): StepInfo {
  const o = obj(v, where);
  return { id: str(o, "id", where), name: str(o, "name", where), optional: bool(o, "optional", where), description: str(o, "description", where) };
}

/** Numeric entries only: `extra` may hold anything an engine reports. */
export function parseMetrics(v: unknown): Metrics {
  const out: Metrics = {};
  if (v === undefined || v === null) return out;
  for (const [k, x] of Object.entries(obj(v, "metrics"))) {
    if (typeof x === "number" && Number.isFinite(x)) out[k] = x;
  }
  return out;
}

export function parseFlowEvent(v: unknown, where = "FlowEvent"): FlowEvent {
  const o = obj(v, where);
  const kind = str(o, "event", where);
  switch (kind) {
    case "flow_started":
      return {
        event: kind,
        flow: str(o, "flow", where),
        run_dir: str(o, "run_dir", where),
        steps: arr(o["steps"], `${where}.steps`).map((s, i) => parseStep(s, `${where}.steps[${i}]`)),
      };
    case "step_started":
      return { event: kind, id: str(o, "id", where) };
    case "step_log":
      return { event: kind, id: str(o, "id", where), line: str(o, "line", where) };
    case "step_finished":
      return {
        event: kind,
        id: str(o, "id", where),
        state: oneOf(o, "state", STATES, where),
        duration_ms: num(o, "duration_ms", where),
        metrics: parseMetrics(o["metrics"]),
      };
    case "diagnostic":
      return { event: kind, id: str(o, "id", where), diagnostic: parseDiagnostic(o["diagnostic"], `${where}.diagnostic`) };
    case "artifact":
      return { event: kind, id: str(o, "id", where), kind: str(o, "kind", where), path: str(o, "path", where) };
    case "flow_finished":
      return { event: kind, ok: bool(o, "ok", where), cancelled: bool(o, "cancelled", where), summary: str(o, "summary", where) };
    default:
      throw new ShapeError(`${where}.event`, "a known flow event", kind);
  }
}

export function parseEventPayload(v: unknown): FlowEventPayload {
  const o = obj(v, "FlowEventPayload");
  return { run_id: str(o, "run_id", "FlowEventPayload"), event: parseFlowEvent(o["event"], "FlowEventPayload.event") };
}

export function parseInfo(v: unknown): FlowInfo {
  const w = "FlowInfo";
  const o = obj(v, w);
  const cls = o["pdk_class"];
  return {
    flow: str(o, "flow", w),
    pdk: strOrNull(o, "pdk", w),
    pdk_class: cls === null || cls === undefined ? null : oneOf(o, "pdk_class", CLASSES, w),
    banner: strOrNull(o, "banner", w),
    manufacturable: bool(o, "manufacturable", w),
    steps: arr(o["steps"], `${w}.steps`).map((s, i) => parseStep(s, `${w}.steps[${i}]`)),
    note: strOrNull(o, "note", w),
  };
}

export function parseResult(v: unknown): FlowResult {
  const w = "FlowResult";
  const o = obj(v, w);
  return {
    flow: str(o, "flow", w),
    pdk: str(o, "pdk", w),
    ok: bool(o, "ok", w),
    cancelled: bool(o, "cancelled", w),
    summary: str(o, "summary", w),
    run_dir: str(o, "run_dir", w),
    duration_ms: num(o, "duration_ms", w),
  };
}

export function parseRuns(v: unknown): RunEntry[] {
  return arr(v, "RunEntry[]").map((x, i) => {
    const w = `RunEntry[${i}]`;
    const o = obj(x, w);
    const d = o["duration_ms"];
    return {
      op: str(o, "op", w),
      name: str(o, "name", w),
      dir: str(o, "dir", w),
      status: oneOf(o, "status", STATUSES, w),
      started: strOrNull(o, "started", w),
      duration_ms: typeof d === "number" ? d : null,
      summary: str(o, "summary", w),
      errors: num(o, "errors", w),
      warnings: num(o, "warnings", w),
      problem: strOrNull(o, "problem", w),
    };
  });
}

function parseRef(v: unknown, where: string): RunRef {
  const o = obj(v, where);
  return { id: str(o, "id", where), status: oneOf(o, "status", STATUSES, where), started: strOrNull(o, "started", where), summary: str(o, "summary", where) };
}

export function parseDiff(v: unknown): RunDiff {
  const w = "RunDiff";
  const o = obj(v, w);
  return {
    a: parseRef(o["a"], `${w}.a`),
    b: parseRef(o["b"], `${w}.b`),
    status_changed: bool(o, "status_changed", w),
    metrics: arr(o["metrics"], `${w}.metrics`).map((x, i): MetricDelta => {
      const m = `${w}.metrics[${i}]`;
      const d = obj(x, m);
      const delta = d["delta"];
      const pct = d["pct"];
      return {
        key: str(d, "key", m),
        a: d["a"] ?? null,
        b: d["b"] ?? null,
        delta: typeof delta === "number" ? delta : null,
        pct: typeof pct === "number" ? pct : null,
        unit: str(d, "unit", m),
        judgement: oneOf(d, "judgement", JUDGEMENTS, m),
      };
    }),
  };
}
