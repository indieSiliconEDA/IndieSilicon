// Runtime validation of what Rust sends (see `types.ts`). A drift between the Rust payloads and the types fails
// loudly here, and in the fixture test, instead of rendering `undefined`.

import type {
  AutopilotEvent,
  AutopilotPayload,
  Budget,
  Catalog,
  CatalogModel,
  ContextInfo,
  Decision,
  GuideSource,
  LocalStatus,
  ModelActivity,
  ModelState,
  ModelStatus,
  NextStep,
  Outcome,
  PdkKind,
  PrepareResult,
  ProposalBatch,
  ProposalFile,
  PullEvent,
  PullPayload,
  PullResult,
  Purpose,
  RecommendView,
  RunNextStep,
  Step,
  StopReason,
  StoreInfo,
} from "./types.ts";

type Obj = Record<string, unknown>;

function obj(v: unknown, at: string): Obj {
  if (typeof v !== "object" || v === null || Array.isArray(v)) throw new Error(`${at}: expected an object`);
  return v as Obj;
}
function str(o: Obj, key: string, at: string): string {
  const v = o[key];
  if (typeof v !== "string") throw new Error(`${at}.${key}: expected a string`);
  return v;
}
function num(o: Obj, key: string, at: string): number {
  const v = o[key];
  if (typeof v !== "number" || !Number.isFinite(v)) throw new Error(`${at}.${key}: expected a number`);
  return v;
}
function bool(o: Obj, key: string, at: string): boolean {
  const v = o[key];
  if (typeof v !== "boolean") throw new Error(`${at}.${key}: expected a boolean`);
  return v;
}
function arr(o: Obj, key: string, at: string): unknown[] {
  const v = o[key];
  if (!Array.isArray(v)) throw new Error(`${at}.${key}: expected an array`);
  return v;
}
function optStr(o: Obj, key: string): string | undefined {
  return typeof o[key] === "string" ? (o[key] as string) : undefined;
}
function optNum(o: Obj, key: string): number | undefined {
  return typeof o[key] === "number" ? (o[key] as number) : undefined;
}
function nullStr(o: Obj, key: string, at: string): string | null {
  const v = o[key];
  if (v === null || v === undefined) return null;
  if (typeof v !== "string") throw new Error(`${at}.${key}: expected a string or null`);
  return v;
}
function oneOf<T extends string>(o: Obj, key: string, values: readonly T[], at: string): T {
  const v = str(o, key, at);
  if (!(values as readonly string[]).includes(v)) throw new Error(`${at}.${key}: unexpected value '${v}'`);
  return v as T;
}
function nullOneOf<T extends string>(o: Obj, key: string, values: readonly T[], at: string): T | null {
  return o[key] === null || o[key] === undefined ? null : oneOf(o, key, values, at);
}

const STATES = ["ollama_missing", "ollama_not_running", "model_missing", "model_needs_context", "ready", "endpoint_not_allowed"] as const satisfies readonly ModelState[];
const STEP_NAMES = ["lint", "sim", "formal", "synth", "flow", "signoff"] as const satisfies readonly Step[];
const PURPOSES = ["write", "repair"] as const satisfies readonly Purpose[];
const DECISIONS = ["approve", "reject", "pending"] as const satisfies readonly Decision[];
const PDK_KINDS = ["fab", "learning"] as const satisfies readonly PdkKind[];
const OUTCOMES = ["succeeded", "failed", "budget_exhausted", "waiting_for_approval", "rejected", "cancelled"] as const satisfies readonly Outcome[];
const REASONS = [
  "step_failed",
  "repair_limit",
  "no_proposal",
  "max_steps",
  "max_model_time",
  "max_tokens",
  "waiting_for_approval",
  "rejected",
  "cancelled",
  "model_error",
  "step_error",
  "apply_failed",
  "setup",
] as const satisfies readonly StopReason[];

function parseNextStep(v: unknown, at: string): NextStep {
  const o = obj(v, at);
  const next: NextStep = { message: str(o, "message", at) };
  for (const k of ["url", "action", "tag"] as const) {
    const s = optStr(o, k);
    if (s !== undefined) next[k] = s;
  }
  return next;
}

function parseStore(v: unknown): StoreInfo {
  const o = obj(v, "store");
  return { path: str(o, "path", "store"), source: str(o, "source", "store"), free_bytes: optNum(o, "free_bytes"), total_bytes: optNum(o, "total_bytes") };
}

function parseContext(v: unknown): ContextInfo {
  const o = obj(v, "context");
  return {
    tokens: num(o, "tokens", "context"),
    source: oneOf(o, "source", ["requested", "loaded", "modelfile", "env", "assumed_default"], "context"),
    sufficient: bool(o, "sufficient", "context"),
    model_max: optNum(o, "model_max"),
  };
}

function parseLocal(v: unknown): LocalStatus {
  const o = obj(v, "local");
  const status: LocalStatus = {
    state: oneOf(o, "state", STATES, "local"),
    ollama_installed: bool(o, "ollama_installed", "local"),
    running: bool(o, "running", "local"),
    base_url: str(o, "base_url", "local"),
    configured_model: str(o, "configured_model", "local"),
    models: arr(o, "models", "local").map((m) => String(m)),
    store: parseStore(o["store"]),
    next_step: parseNextStep(o["next_step"], "local.next_step"),
  };
  const path = optStr(o, "ollama_path");
  if (path !== undefined) status.ollama_path = path;
  if (o["context"] !== undefined && o["context"] !== null) status.context = parseContext(o["context"]);
  return status;
}

export function parseModelStatus(v: unknown): ModelStatus {
  const o = obj(v, "status");
  return {
    provider: oneOf(o, "provider", ["claude", "local"], "status"),
    model: str(o, "model", "status"),
    claude_model: str(o, "claude_model", "status"),
    claude_configured: bool(o, "claude_configured", "status"),
    allow_remote: bool(o, "allow_remote", "status"),
    local: parseLocal(o["local"]),
    ...(o["ollama"] != null && { ollama: parseLocal(o["ollama"]) }),
  };
}

function parseCatalogModel(v: unknown): CatalogModel {
  const o = obj(v, "model");
  return {
    id: str(o, "id", "model"),
    name: str(o, "name", "model"),
    tag: str(o, "tag", "model"),
    size_bytes: num(o, "size_bytes", "model"),
    ram_gb: num(o, "ram_gb", "model"),
    vram_gb: num(o, "vram_gb", "model"),
    licence_id: str(o, "licence_id", "model"),
    licence_class: oneOf(o, "licence_class", ["permissive", "non-commercial"], "model"),
    licence_url: str(o, "licence_url", "model"),
    tested: bool(o, "tested", "model"),
    notes: str(o, "notes", "model"),
    licence_label: str(o, "licence_label", "model"),
  };
}

export function parseCatalog(v: unknown): Catalog {
  const o = obj(v, "catalog");
  return { checked: str(o, "checked", "catalog"), default_family: str(o, "default_family", "catalog"), models: arr(o, "models", "catalog").map(parseCatalogModel) };
}

export function parseRecommend(v: unknown): RecommendView {
  const o = obj(v, "recommend");
  const hw = obj(o["hardware"], "hardware");
  const rec = obj(o["recommendation"], "recommendation");
  return {
    hardware: {
      total_ram_bytes: num(hw, "total_ram_bytes", "hardware"),
      free_ram_bytes: num(hw, "free_ram_bytes", "hardware"),
      gpu_name: nullStr(hw, "gpu_name", "hardware"),
      gpu_vram_mib: optNum(hw, "gpu_vram_mib") ?? null,
    },
    recommendation: {
      tag: str(rec, "tag", "recommendation"),
      name: str(rec, "name", "recommendation"),
      reason: str(rec, "reason", "recommendation"),
      alternatives: arr(rec, "alternatives", "recommendation").map((a) => {
        const x = obj(a, "alternative");
        return { tag: str(x, "tag", "alternative"), fits: bool(x, "fits", "alternative") };
      }),
    },
  };
}

function parsePullEvent(v: unknown): PullEvent {
  const o = obj(v, "pull event");
  const e: PullEvent = { status: str(o, "status", "pull"), bytes_done: num(o, "bytes_done", "pull"), bytes_total: num(o, "bytes_total", "pull"), finished: bool(o, "finished", "pull") };
  const digest = optStr(o, "digest");
  if (digest !== undefined) e.digest = digest;
  const percent = optNum(o, "percent");
  if (percent !== undefined) e.percent = percent;
  const speed = optNum(o, "bytes_per_sec");
  if (speed !== undefined) e.bytes_per_sec = speed;
  return e;
}

function parsePullResult(v: unknown): PullResult {
  const o = obj(v, "pull result");
  const at = "pull result";
  const kind = str(o, "result", at);
  switch (kind) {
    case "done":
      return { result: "done", tag: str(o, "tag", at), bytes: num(o, "bytes", at) };
    case "cancelled":
      return { result: "cancelled", tag: str(o, "tag", at), message: str(o, "message", at) };
    case "licence_not_accepted":
      return { result: kind, tag: str(o, "tag", at), licence_id: str(o, "licence_id", at), licence_label: str(o, "licence_label", at), licence_url: str(o, "licence_url", at), message: str(o, "message", at) };
    case "not_enough_disk":
      return { result: kind, tag: str(o, "tag", at), need_bytes: num(o, "need_bytes", at), free_bytes: num(o, "free_bytes", at), store: str(o, "store", at), message: str(o, "message", at) };
    case "unknown_model":
      return { result: kind, tag: str(o, "tag", at), message: str(o, "message", at) };
    case "not_allowed":
    case "failed":
      return { result: kind, message: str(o, "message", at) };
    default:
      throw new Error(`pull result: unknown result '${kind}'`);
  }
}

export function parsePullPayload(v: unknown): PullPayload {
  const o = obj(v, "pull payload");
  const type = str(o, "type", "pull payload");
  if (type === "progress") return { type, tag: str(o, "tag", "pull payload"), event: parsePullEvent(o["event"]) };
  if (type === "result") return { type, tag: str(o, "tag", "pull payload"), result: parsePullResult(o["result"]) };
  throw new Error(`pull payload.type: unknown type '${type}'`);
}

export function parsePrepare(v: unknown): PrepareResult {
  const o = obj(v, "prepare");
  const r: PrepareResult = { base_model: str(o, "base_model", "prepare"), derived_model: str(o, "derived_model", "prepare"), num_ctx: num(o, "num_ctx", "prepare"), message: str(o, "message", "prepare") };
  const at = optStr(o, "recorded_in");
  if (at !== undefined) r.recorded_in = at;
  return r;
}

export function parseGuideSources(v: unknown): GuideSource[] {
  if (!Array.isArray(v)) throw new Error("sources: expected an array");
  return v.map((c) => {
    const o = obj(c, "source");
    return { text: str(o, "text", "source"), source: str(o, "source", "source"), heading: str(o, "heading", "source"), url_or_path: str(o, "url_or_path", "source"), score: num(o, "score", "source") };
  });
}

// ---- autopilot ----

function parseBudget(v: unknown): Budget {
  const o = obj(v, "budget");
  return { max_steps: num(o, "max_steps", "budget"), max_repairs: num(o, "max_repairs", "budget"), max_model_secs: num(o, "max_model_secs", "budget"), max_tokens: num(o, "max_tokens", "budget") };
}

function parseBatch(o: Obj): ProposalBatch {
  return {
    batch: num(o, "batch", "proposal_batch"),
    purpose: oneOf(o, "purpose", PURPOSES, "proposal_batch"),
    step: nullOneOf(o, "step", STEP_NAMES, "proposal_batch"),
    files: arr(o, "files", "proposal_batch").map((f): ProposalFile => {
      const x = obj(f, "proposal file");
      return { path: str(x, "path", "file"), new_file: bool(x, "new_file", "file"), rationale: str(x, "rationale", "file"), diff: str(x, "diff", "file") };
    }),
  };
}

function parseRunNext(v: unknown): RunNextStep | null {
  if (v === null || v === undefined) return null;
  const o = obj(v, "next_step");
  return { command: str(o, "command", "next_step"), note: str(o, "note", "next_step") };
}

function parseActivity(v: unknown): ModelActivity {
  const o = obj(v, "activity");
  const kind = str(o, "kind", "activity");
  const at = `activity(${kind})`;
  switch (kind) {
    case "text":
      return { kind, text: str(o, "text", at) };
    case "tool_call":
      return { kind, id: str(o, "id", at), name: str(o, "name", at), input: o["input"] };
    case "tool_result":
      return { kind, id: str(o, "id", at), name: str(o, "name", at), output: str(o, "output", at), is_error: bool(o, "is_error", at) };
    default:
      throw new Error(`activity.kind: unknown kind '${kind}'`);
  }
}

export function parseAutopilotEvent(v: unknown): AutopilotEvent {
  const o = obj(v, "event");
  const type = str(o, "type", "event");
  const at = `event(${type})`;
  switch (type) {
    case "started":
      return {
        type,
        run_id: str(o, "run_id", at),
        prompt: nullStr(o, "prompt", at),
        provider: str(o, "provider", at),
        model: str(o, "model", at),
        approve_all: bool(o, "approve_all", at),
        pdk: nullStr(o, "pdk", at),
        pdk_kind: nullOneOf(o, "pdk_kind", PDK_KINDS, at),
        steps: arr(o, "steps", at).map((s) => oneOf({ s }, "s", STEP_NAMES, at)),
        budget: parseBudget(o["budget"]),
      };
    case "step_started":
      return { type, step: oneOf(o, "step", STEP_NAMES, at), attempt: num(o, "attempt", at) };
    case "step_finished":
      return { type, step: oneOf(o, "step", STEP_NAMES, at), ok: bool(o, "ok", at), skipped: bool(o, "skipped", at), summary: str(o, "summary", at), run_dir: nullStr(o, "run_dir", at), duration_ms: num(o, "duration_ms", at) };
    case "model_request":
      return { type, purpose: oneOf(o, "purpose", PURPOSES, at), step: nullOneOf(o, "step", STEP_NAMES, at), attempt: num(o, "attempt", at) };
    case "model_activity":
      return { type, activity: parseActivity(o["activity"]) };
    case "model_response":
      return {
        type,
        input_tokens: num(o, "input_tokens", at),
        output_tokens: num(o, "output_tokens", at),
        files: num(o, "files", at),
        rejected: arr(o, "rejected", at).map((r) => String(r)),
        note: str(o, "note", at),
        duration_ms: num(o, "duration_ms", at),
      };
    case "proposal_batch":
      return { type, ...parseBatch(o) };
    case "approval":
      return { type, batch: num(o, "batch", at), decision: oneOf(o, "decision", DECISIONS, at), automatic: bool(o, "automatic", at) };
    case "repair_attempt":
      return { type, step: oneOf(o, "step", STEP_NAMES, at), n: num(o, "n", at), of: num(o, "of", at) };
    case "stopped":
      return { type, reason: oneOf(o, "reason", REASONS, at), step: nullOneOf(o, "step", STEP_NAMES, at), message: str(o, "message", at) };
    case "finished":
      return { type, outcome: oneOf(o, "outcome", OUTCOMES, at), report: str(o, "report", at), report_paths: arr(o, "report_paths", at).map((p) => String(p)), next_step: parseRunNext(o["next_step"]) };
    case "error":
      return { type, message: str(o, "message", at) };
    default:
      throw new Error(`event.type: unknown event '${type}'`);
  }
}

export function parseAutopilotPayload(v: unknown): AutopilotPayload {
  const o = obj(v, "payload");
  return { run: num(o, "run", "payload"), ts_ms: num(o, "ts_ms", "payload"), event: parseAutopilotEvent(o["event"]) };
}
