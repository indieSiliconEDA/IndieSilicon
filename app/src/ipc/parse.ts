// Runtime validators for everything that crosses the Tauri boundary. Rust and TS are
// compiled separately, so a type alone can't prove they agree; these throw a precise
// error ("RunRecord.diagnostics[2].severity: ...") the moment a payload has the wrong
// shape. The bridge runs them on every response and event, and the fixture tests run them
// on JSON produced by the Rust serialisers.

import type {
  BackendStatus,
  CommandRecord,
  CoreEvent,
  Diagnostic,
  DockRun,
  DockRunStatus,
  DoctorReport,
  MissingTop,
  ProjectInfo,
  ProjectStatus,
  ProjectSummary,
  RecentProject,
  RunEventPayload,
  RunFinishedPayload,
  RunLog,
  RunRecord,
  Severity,
  StageId,
  StageState,
  StageStatus,
  StatusCheck,
  TemplateInfo,
  ToolStage,
  ToolStatus,
  TreeNode,
} from "./types.ts";

export class ShapeError extends Error {
  constructor(where: string, expected: string, got: unknown) {
    super(`${where}: expected ${expected}, got ${describe(got)}`);
    this.name = "ShapeError";
  }
}

function describe(v: unknown): string {
  if (v === null) return "null";
  if (Array.isArray(v)) return "array";
  if (typeof v === "string") return `string ${JSON.stringify(v.length > 40 ? v.slice(0, 40) + "..." : v)}`;
  return typeof v;
}

type Obj = Record<string, unknown>;

function obj(v: unknown, where: string): Obj {
  if (typeof v !== "object" || v === null || Array.isArray(v)) throw new ShapeError(where, "object", v);
  return v as Obj;
}

function str(o: Obj, key: string, where: string): string {
  const v = o[key];
  if (typeof v !== "string") throw new ShapeError(`${where}.${key}`, "string", v);
  return v;
}

function num(o: Obj, key: string, where: string): number {
  const v = o[key];
  if (typeof v !== "number" || !Number.isFinite(v)) throw new ShapeError(`${where}.${key}`, "number", v);
  return v;
}

function bool(o: Obj, key: string, where: string): boolean {
  const v = o[key];
  if (typeof v !== "boolean") throw new ShapeError(`${where}.${key}`, "boolean", v);
  return v;
}

function optStr(o: Obj, key: string, where: string): string | undefined {
  const v = o[key];
  if (v === undefined) return undefined;
  if (typeof v !== "string") throw new ShapeError(`${where}.${key}`, "string or absent", v);
  return v;
}

function optNum(o: Obj, key: string, where: string): number | undefined {
  const v = o[key];
  if (v === undefined) return undefined;
  if (typeof v !== "number") throw new ShapeError(`${where}.${key}`, "number or absent", v);
  return v;
}

function list<T>(o: Obj, key: string, where: string, item: (v: unknown, w: string) => T): T[] {
  const v = o[key];
  if (!Array.isArray(v)) throw new ShapeError(`${where}.${key}`, "array", v);
  return v.map((x, i) => item(x, `${where}.${key}[${i}]`));
}

function oneOf<T extends string>(o: Obj, key: string, where: string, allowed: readonly T[]): T {
  const v = o[key];
  if (typeof v !== "string" || !allowed.includes(v as T)) {
    throw new ShapeError(`${where}.${key}`, allowed.map((a) => `"${a}"`).join(" | "), v);
  }
  return v as T;
}

const SEVERITIES: readonly Severity[] = ["note", "warning", "error"];
const STAGES: readonly ToolStage[] = [
  "lint",
  "simulation",
  "formal",
  "synthesis",
  "physical",
  "signoff",
  "language",
  "debug",
  "infra",
];

function strArray(o: Obj, key: string, where: string): string[] {
  return list(o, key, where, (v, w) => {
    if (typeof v !== "string") throw new ShapeError(w, "string", v);
    return v;
  });
}

export function parseDiagnostic(v: unknown, where = "Diagnostic"): Diagnostic {
  const o = obj(v, where);
  const d: Diagnostic = {
    severity: oneOf(o, "severity", where, SEVERITIES),
    tool: str(o, "tool", where),
    message: str(o, "message", where),
  };
  const file = optStr(o, "file", where);
  const line = optNum(o, "line", where);
  const column = optNum(o, "column", where);
  const code = optStr(o, "code", where);
  if (file !== undefined) d.file = file;
  if (line !== undefined) d.line = line;
  if (column !== undefined) d.column = column;
  if (code !== undefined) d.code = code;
  return d;
}

export function parseCoreEvent(v: unknown, where = "Event"): CoreEvent {
  const o = obj(v, where);
  const kind = oneOf(o, "event", where, ["run_started", "command", "line"] as const);
  switch (kind) {
    case "run_started":
      return { event: kind, op: str(o, "op", where), run_dir: str(o, "run_dir", where) };
    case "command":
      return {
        event: kind,
        tool: str(o, "tool", where),
        backend: str(o, "backend", where),
        argv: strArray(o, "argv", where),
      };
    case "line":
      return {
        event: kind,
        stream: oneOf(o, "stream", where, ["stdout", "stderr"] as const),
        text: str(o, "text", where),
      };
  }
}

function parseCommandRecord(v: unknown, where: string): CommandRecord {
  const o = obj(v, where);
  const exit = o["exit_code"];
  if (exit !== null && typeof exit !== "number") throw new ShapeError(`${where}.exit_code`, "number or null", exit);
  return {
    tool: str(o, "tool", where),
    backend: str(o, "backend", where),
    argv: strArray(o, "argv", where),
    exit_code: exit,
    duration_ms: num(o, "duration_ms", where),
    timed_out: bool(o, "timed_out", where),
    cancelled: bool(o, "cancelled", where),
  };
}

export function parseRunRecord(v: unknown, where = "RunRecord"): RunRecord {
  const o = obj(v, where);
  const started = str(o, "started", where);
  if (Number.isNaN(Date.parse(started))) throw new ShapeError(`${where}.started`, "RFC 3339 timestamp", started);
  return {
    op: str(o, "op", where),
    ok: bool(o, "ok", where),
    summary: str(o, "summary", where),
    run_dir: str(o, "run_dir", where),
    started,
    duration_ms: num(o, "duration_ms", where),
    commands: list(o, "commands", where, parseCommandRecord),
    diagnostics: list(o, "diagnostics", where, parseDiagnostic),
    metrics: obj(o["metrics"], `${where}.metrics`),
    artifacts: strArray(o, "artifacts", where),
  };
}

function parseBackendStatus(v: unknown, where: string): BackendStatus {
  const o = obj(v, where);
  return { label: str(o, "label", where), available: bool(o, "available", where) };
}

function parseToolStatus(v: unknown, where: string): ToolStatus {
  const o = obj(v, where);
  const t: ToolStatus = {
    name: str(o, "name", where),
    purpose: str(o, "purpose", where),
    stage: oneOf(o, "stage", where, STAGES),
    phase: num(o, "phase", where),
    found: bool(o, "found", where),
  };
  const backend = optStr(o, "backend", where);
  const program = optStr(o, "program", where);
  const version = optStr(o, "version", where);
  if (backend !== undefined) t.backend = backend;
  if (program !== undefined) t.program = program;
  if (version !== undefined) t.version = version;
  return t;
}

export function parseDoctorReport(v: unknown, where = "DoctorReport"): DoctorReport {
  const o = obj(v, where);
  return {
    backends: list(o, "backends", where, parseBackendStatus),
    tools: list(o, "tools", where, parseToolStatus),
  };
}

/** `{ distro, path }` when the project is stored inside a WSL distro, else null (absent in old fixtures). */
function parseEngine(v: unknown, where: string): { distro: string; path: string } | null {
  if (v === null || v === undefined) return null;
  const o = obj(v, where);
  return { distro: str(o, "distro", where), path: str(o, "path", where) };
}

export function parseProjectInfo(v: unknown, where = "ProjectInfo"): ProjectInfo {
  const o = obj(v, where);
  return {
    name: str(o, "name", where),
    root: str(o, "root", where),
    top: str(o, "top", where),
    backends: list(o, "backends", where, parseBackendStatus),
    has_sim: o["has_sim"] !== false,
    has_tests: o["has_tests"] === true,
    sim_top: typeof o["sim_top"] === "string" ? o["sim_top"] : null,
    engine: parseEngine(o["engine"], `${where}.engine`),
  };
}

export function parseMissingTops(v: unknown, where = "MissingTop[]"): MissingTop[] {
  if (!Array.isArray(v)) throw new ShapeError(where, "array", v);
  return v.map((x, i) => {
    const w = `${where}[${i}]`;
    const o = obj(x, w);
    const role = str(o, "role", w);
    if (role !== "design" && role !== "testbench") throw new ShapeError(`${w}.role`, '"design" or "testbench"', role);
    return {
      role,
      name: str(o, "name", w),
      found: list(o, "found", w, (f, fw) => {
        const fo = obj(f, fw);
        return { module: str(fo, "module", fw), path: str(fo, "path", fw) };
      }),
    };
  });
}

export function parseTemplates(v: unknown, where = "TemplateInfo[]"): TemplateInfo[] {
  if (!Array.isArray(v)) throw new ShapeError(where, "array", v);
  return v.map((x, i) => {
    const o = obj(x, `${where}[${i}]`);
    return { name: str(o, "name", where), description: str(o, "description", where) };
  });
}

function parseTreeNode(v: unknown, where: string): TreeNode {
  const o = obj(v, where);
  const node: TreeNode = {
    name: str(o, "name", where),
    path: str(o, "path", where),
    kind: oneOf(o, "kind", where, ["file", "dir"] as const),
  };
  if (o["children"] !== undefined) node.children = list(o, "children", where, parseTreeNode);
  return node;
}

export function parseTree(v: unknown, where = "TreeNode[]"): TreeNode[] {
  if (!Array.isArray(v)) throw new ShapeError(where, "array", v);
  return v.map((x, i) => parseTreeNode(x, `${where}[${i}]`));
}

export function parseRunEventPayload(v: unknown, where = "RunEventPayload"): RunEventPayload {
  const o = obj(v, where);
  return { run_id: str(o, "run_id", where), event: parseCoreEvent(o["event"], `${where}.event`) };
}

export function parseRunFinishedPayload(v: unknown, where = "RunFinishedPayload"): RunFinishedPayload {
  const o = obj(v, where);
  const out: RunFinishedPayload = { run_id: str(o, "run_id", where) };
  const error = optStr(o, "error", where);
  if (o["record"] !== undefined) out.record = parseRunRecord(o["record"], `${where}.record`);
  if (error !== undefined) out.error = error;
  if ((out.record === undefined) === (out.error === undefined)) {
    throw new ShapeError(where, "exactly one of record or error", o);
  }
  return out;
}

const STAGE_IDS: readonly StageId[] = ["design", "verify", "synthesize", "implement", "analyze"];
const STAGE_STATES: readonly StageState[] = ["not_run", "ok", "warn", "fail"];

function strOrNull(o: Obj, key: string, where: string): string | null {
  const v = o[key];
  if (v === null) return null;
  if (typeof v !== "string") throw new ShapeError(`${where}.${key}`, "string or null", v);
  return v;
}

function parseStatusCheck(v: unknown, where: string): StatusCheck {
  const o = obj(v, where);
  return {
    id: str(o, "id", where),
    label: str(o, "label", where),
    state: oneOf(o, "state", where, STAGE_STATES),
    run: strOrNull(o, "run", where),
    finished_at: strOrNull(o, "finished_at", where),
  };
}

function parseStageStatus(v: unknown, where: string): StageStatus {
  const o = obj(v, where);
  return {
    stage: oneOf(o, "stage", where, STAGE_IDS),
    state: oneOf(o, "state", where, STAGE_STATES),
    summary: str(o, "summary", where),
    checks: list(o, "checks", where, parseStatusCheck),
  };
}

export function parseProjectStatus(v: unknown, where = "ProjectStatus"): ProjectStatus {
  const o = obj(v, where);
  const stages = list(o, "stages", where, parseStageStatus);
  if (stages.map((s) => s.stage).join() !== STAGE_IDS.join()) {
    throw new ShapeError(`${where}.stages`, "the five stages in order", stages.map((s) => s.stage));
  }
  const pdk = o["pdk_class"];
  if (pdk !== null && pdk !== "fab" && pdk !== "learning") {
    throw new ShapeError(`${where}.pdk_class`, '"fab" | "learning" | null', pdk);
  }
  return { stages, pdk_class: pdk, learning_note: strOrNull(o, "learning_note", where) };
}

function numOrNull(o: Obj, key: string, where: string): number | null {
  const v = o[key];
  if (v === null) return null;
  if (typeof v !== "number" || !Number.isFinite(v)) throw new ShapeError(`${where}.${key}`, "number or null", v);
  return v;
}

function nullable<T>(o: Obj, key: string, where: string, item: (o: Obj, w: string) => T): T | null {
  const v = o[key];
  return v === null ? null : item(obj(v, `${where}.${key}`), `${where}.${key}`);
}

export function parseProjectSummary(v: unknown, where = "ProjectSummary"): ProjectSummary {
  const o = obj(v, where);
  const pdk = o["pdk_class"];
  if (pdk !== null && pdk !== "fab" && pdk !== "learning") throw new ShapeError(`${where}.pdk_class`, '"fab" | "learning" | null', pdk);
  return {
    name: str(o, "name", where),
    pdk: strOrNull(o, "pdk", where),
    pdk_class: pdk,
    learning_note: strOrNull(o, "learning_note", where),
    top: str(o, "top", where),
    modified: strOrNull(o, "modified", where),
    language: strOrNull(o, "language", where),
    constraints: nullable(o, "constraints", where, (c, w) => ({ clock_port: str(c, "clock_port", w), clock_period_ns: num(c, "clock_period_ns", w) })),
    last_run: nullable(o, "last_run", where, (r, w) => ({ op: str(r, "op", w), ok: bool(r, "ok", w), finished_at: strOrNull(r, "finished_at", w), summary: str(r, "summary", w) })),
    synth: nullable(o, "synth", where, (s, w) => ({ run: str(s, "run", w), cells: numOrNull(s, "cells", w), area_um2: numOrNull(s, "area_um2", w) })),
    sta: nullable(o, "sta", where, (s, w) => ({ run: str(s, "run", w), wns_ns: numOrNull(s, "wns_ns", w), fmax_mhz: numOrNull(s, "fmax_mhz", w) })),
  };
}

export function parseRecentProjects(v: unknown, where = "RecentProject[]"): RecentProject[] {
  if (!Array.isArray(v)) throw new ShapeError(where, "array", v);
  return v.map((x, i) => {
    const w = `${where}[${i}]`;
    const o = obj(x, w);
    return {
      path: str(o, "path", w),
      name: str(o, "name", w),
      opened_at: str(o, "opened_at", w),
      summary: o["summary"] === null ? null : parseProjectSummary(o["summary"], `${w}.summary`),
      engine: parseEngine(o["engine"], `${w}.engine`),
    };
  });
}

const DOCK_STATUSES: readonly DockRunStatus[] = ["ok", "failed", "cancelled", "incomplete", "corrupt"];

export function parseDockRuns(v: unknown, where = "DockRun[]"): DockRun[] {
  if (!Array.isArray(v)) throw new ShapeError(where, "array", v);
  return v.map((x, i) => {
    const w = `${where}[${i}]`;
    const o = obj(x, w);
    const status = DOCK_STATUSES.find((s) => s === o["status"]);
    if (!status) throw new ShapeError(`${w}.status`, DOCK_STATUSES.join(" | "), o["status"]);
    return {
      number: num(o, "number", w),
      id: str(o, "id", w),
      op: str(o, "op", w),
      name: str(o, "name", w),
      status,
      duration_ms: numOrNull(o, "duration_ms", w),
      started: strOrNull(o, "started", w),
      summary: str(o, "summary", w),
      design: str(o, "design", w),
      errors: num(o, "errors", w),
      warnings: num(o, "warnings", w),
    };
  });
}

export function parseRunLog(v: unknown, where = "RunLog"): RunLog {
  const o = obj(v, where);
  return { text: str(o, "text", where), truncated: bool(o, "truncated", where), total_bytes: num(o, "total_bytes", where) };
}
