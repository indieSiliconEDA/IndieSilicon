// The wizard's data and rules, with no React and no Tauri: types that mirror
// `app/src-tauri/src/onboarding.rs`, parsers for what crosses the boundary (tested against the
// JSON the Rust test writes), and the pure functions that decide which step is next.

import { parseDoctorReport } from "../../ipc/parse.ts";
import type { DoctorReport } from "../../ipc/types.ts";

export const STEP_IDS = ["check", "tools", "wsl", "engine", "pdk", "project", "done"] as const;
export type StepId = (typeof STEP_IDS)[number];
export type StepStatus = "done" | "skipped" | "failed";

export const STEP_TITLES: Record<StepId, string> = {
  check: "Check this computer",
  tools: "Install the tools",
  wsl: "WSL2, Linux on Windows",
  engine: "Add the engine",
  pdk: "Choose a PDK",
  project: "Create a project",
  done: "All set",
};

export interface StepRecord {
  status: StepStatus;
  message: string | null;
}

export interface WizardState {
  version: 1;
  completed: boolean;
  steps: Partial<Record<StepId, StepRecord>>;
  /** WSL2 was enabled and Windows has not restarted yet, as far as the wizard knows. */
  wsl_reboot_pending: boolean;
}

export const FRESH_STATE: WizardState = { version: 1, completed: false, steps: {}, wsl_reboot_pending: false };

export interface InstallInfo {
  name: string;
  version: string;
  path: string;
  size_bytes: number;
}
export interface ToolsStatus {
  pinned_version: string;
  current: InstallInfo | null;
  up_to_date: boolean;
}
export interface Engine {
  kind: "wsl" | "docker";
  name: string;
  version: string;
  dir: string | null;
}
export interface EngineRecord {
  current: Engine | null;
  previous: Engine | null;
}
export type WslState = "not_windows" | "not_installed" | "ready";

export interface Detect {
  os: string;
  arch: string;
  doctor: DoctorReport;
  tools_dir: string;
  tools: ToolsStatus | null;
  wsl: WslState;
  wsl_distros: string[];
  docker: string | null;
  engine: EngineRecord;
}

export interface EnableOutcome {
  ok: boolean;
  needs_reboot: boolean;
  needs_admin: boolean;
  output: string;
}
export interface ChangeReport {
  engine: Engine;
  dropped: Engine | null;
}
export interface PdkInfo {
  name: string;
  title: string;
  node: string;
  class_label: string;
  size_gb: number;
  installed: boolean | null;
}
export interface DiagSummary {
  path: string;
  entries: string[];
  bytes: number;
  sources_included: boolean;
}
export interface UpdateInfo {
  configured: boolean;
  available: boolean;
  version: string | null;
  notes: string | null;
}
export interface Progress {
  step: string;
  text: string;
  done: number | null;
  total: number | null;
}

// ------------------------------------------------------------------------------ parsers

type Obj = Record<string, unknown>;

function obj(v: unknown, where: string): Obj {
  if (typeof v !== "object" || v === null || Array.isArray(v)) throw new Error(`${where}: expected an object`);
  return v as Obj;
}
const str = (o: Obj, k: string, w: string): string => {
  if (typeof o[k] !== "string") throw new Error(`${w}.${k}: expected a string`);
  return o[k];
};
const optStr = (o: Obj, k: string, w: string): string | null => {
  if (o[k] === null || o[k] === undefined) return null;
  return str(o, k, w);
};
const num = (o: Obj, k: string, w: string): number => {
  if (typeof o[k] !== "number") throw new Error(`${w}.${k}: expected a number`);
  return o[k];
};
const optNum = (o: Obj, k: string): number | null => (typeof o[k] === "number" ? o[k] : null);
const bool = (o: Obj, k: string, w: string): boolean => {
  if (typeof o[k] !== "boolean") throw new Error(`${w}.${k}: expected a boolean`);
  return o[k];
};

export function parseState(v: unknown): WizardState {
  const w = "WizardState";
  const o = obj(v, w);
  const steps: Partial<Record<StepId, StepRecord>> = {};
  for (const [id, raw] of Object.entries(obj(o["steps"], `${w}.steps`))) {
    if (!(STEP_IDS as readonly string[]).includes(id)) throw new Error(`${w}.steps: unknown step '${id}'`);
    const r = obj(raw, `${w}.steps.${id}`);
    const status = str(r, "status", `${w}.steps.${id}`);
    if (status !== "done" && status !== "skipped" && status !== "failed") throw new Error(`${w}.steps.${id}.status: '${status}'`);
    steps[id as StepId] = { status, message: optStr(r, "message", `${w}.steps.${id}`) };
  }
  return { version: 1, completed: bool(o, "completed", w), steps, wsl_reboot_pending: bool(o, "wsl_reboot_pending", w) };
}

export function parseEngine(v: unknown, where = "Engine"): Engine {
  const o = obj(v, where);
  const kind = str(o, "kind", where);
  if (kind !== "wsl" && kind !== "docker") throw new Error(`${where}.kind: '${kind}'`);
  return { kind, name: str(o, "name", where), version: str(o, "version", where), dir: optStr(o, "dir", where) };
}

const optEngine = (o: Obj, k: string, w: string): Engine | null => (o[k] == null ? null : parseEngine(o[k], `${w}.${k}`));

function parseInstallInfo(v: unknown, where: string): InstallInfo {
  const o = obj(v, where);
  return { name: str(o, "name", where), version: str(o, "version", where), path: str(o, "path", where), size_bytes: num(o, "size_bytes", where) };
}

export function parseDetect(v: unknown): Detect {
  const w = "Detect";
  const o = obj(v, w);
  const wsl = str(o, "wsl", w);
  if (wsl !== "not_windows" && wsl !== "not_installed" && wsl !== "ready") throw new Error(`${w}.wsl: '${wsl}'`);
  const tools = o["tools"] == null ? null : obj(o["tools"], `${w}.tools`);
  const eng = obj(o["engine"], `${w}.engine`);
  const distros = o["wsl_distros"];
  if (!Array.isArray(distros) || distros.some((d) => typeof d !== "string")) throw new Error(`${w}.wsl_distros: expected strings`);
  return {
    os: str(o, "os", w),
    arch: str(o, "arch", w),
    doctor: parseDoctorReport(o["doctor"], `${w}.doctor`),
    tools_dir: str(o, "tools_dir", w),
    tools: tools && {
      pinned_version: str(tools, "pinned_version", `${w}.tools`),
      current: tools["current"] == null ? null : parseInstallInfo(tools["current"], `${w}.tools.current`),
      up_to_date: bool(tools, "up_to_date", `${w}.tools`),
    },
    wsl,
    wsl_distros: distros as string[],
    docker: optStr(o, "docker", w),
    engine: { current: optEngine(eng, "current", `${w}.engine`), previous: optEngine(eng, "previous", `${w}.engine`) },
  };
}

export function parseEnable(v: unknown): EnableOutcome {
  const w = "EnableOutcome";
  const o = obj(v, w);
  return { ok: bool(o, "ok", w), needs_reboot: bool(o, "needs_reboot", w), needs_admin: bool(o, "needs_admin", w), output: str(o, "output", w) };
}

export interface Drive {
  path: string;
  free_bytes: number;
  total_bytes: number;
}

export function parseDrives(v: unknown): Drive[] {
  if (!Array.isArray(v)) throw new Error("drives: expected a list");
  return v.map((d) => {
    const o = obj(d, "Drive");
    if (typeof o["path"] !== "string" || typeof o["free_bytes"] !== "number" || typeof o["total_bytes"] !== "number") throw new Error("Drive: bad shape");
    return { path: o["path"], free_bytes: o["free_bytes"], total_bytes: o["total_bytes"] };
  });
}

export interface EverythingReport {
  engine: string;
  pdks: string[];
}

export function parseEverything(v: unknown): EverythingReport {
  const o = obj(v, "EverythingReport");
  const pdks = o["pdks"];
  if (typeof o["engine"] !== "string" || !Array.isArray(pdks) || !pdks.every((p) => typeof p === "string")) throw new Error("EverythingReport: bad shape");
  return { engine: o["engine"], pdks };
}

export function parseChange(v: unknown): ChangeReport {
  const o = obj(v, "ChangeReport");
  return { engine: parseEngine(o["engine"], "ChangeReport.engine"), dropped: optEngine(o, "dropped", "ChangeReport") };
}

export function parsePdks(v: unknown): PdkInfo[] {
  if (!Array.isArray(v)) throw new Error("PdkStatus[]: expected an array");
  return v.map((x, i) => {
    const w = `PdkStatus[${i}]`;
    const o = obj(x, w);
    return {
      name: str(o, "name", w),
      title: str(o, "title", w),
      node: str(o, "node", w),
      class_label: str(o, "class_label", w),
      size_gb: num(o, "size_gb", w),
      installed: typeof o["installed"] === "boolean" ? o["installed"] : null,
    };
  });
}

export function parseDiag(v: unknown): DiagSummary {
  const w = "Summary";
  const o = obj(v, w);
  const entries = o["entries"];
  if (!Array.isArray(entries) || entries.some((e) => typeof e !== "string")) throw new Error(`${w}.entries: expected strings`);
  return { path: str(o, "path", w), entries: entries as string[], bytes: num(o, "bytes", w), sources_included: bool(o, "sources_included", w) };
}

export function parseUpdate(v: unknown): UpdateInfo {
  const w = "UpdateInfo";
  const o = obj(v, w);
  return { configured: bool(o, "configured", w), available: bool(o, "available", w), version: optStr(o, "version", w), notes: optStr(o, "notes", w) };
}

export function parseProgress(v: unknown): Progress {
  const w = "Progress";
  const o = obj(v, w);
  return { step: str(o, "step", w), text: str(o, "text", w), done: optNum(o, "done"), total: optNum(o, "total") };
}

// ----------------------------------------------------------------------------- the rules

export const isWindows = (os: string): boolean => os === "windows";

/** The WSL step only exists on Windows. */
export function visibleSteps(os: string): StepId[] {
  return STEP_IDS.filter((s) => s !== "wsl" || isWindows(os));
}

export function setStep(state: WizardState, id: StepId, status: StepStatus, message: string | null = null): WizardState {
  return { ...state, steps: { ...state.steps, [id]: { status, message } } };
}

/** The step to show: the first one that is neither done nor skipped (a failed step is shown again). */
export function currentStep(state: WizardState, os: string): StepId {
  const open = visibleSteps(os).find((s) => s !== "done" && !["done", "skipped"].includes(state.steps[s]?.status ?? ""));
  return open ?? "done";
}

/**
 * What a fresh look at the machine settles by itself: WSL is skipped off Windows and done once
 * `wsl --status` answers (that also ends a pending restart); tools are done when the pinned
 * version is installed; the engine is done when one is recorded. This is how the wizard resumes
 * after Windows restarted.
 */
export function applyDetect(state: WizardState, d: Detect): WizardState {
  let s = state;
  const st = (id: StepId) => s.steps[id]?.status;
  if (!isWindows(d.os) && st("wsl") !== "skipped") s = setStep(s, "wsl", "skipped", "Not needed on this system");
  if (isWindows(d.os) && d.wsl === "ready") {
    if (st("wsl") !== "done") s = setStep(s, "wsl", "done", "WSL2 is on");
    if (s.wsl_reboot_pending) s = { ...s, wsl_reboot_pending: false };
  }
  if (d.tools?.up_to_date && st("tools") !== "done") s = setStep(s, "tools", "done", `Version ${d.tools.pinned_version}`);
  if (d.engine.current && st("engine") !== "done") s = setStep(s, "engine", "done", d.engine.current.name);
  return s;
}

export type WslView = "not_applicable" | "ready" | "enable" | "restart";

export function wslView(d: Detect, s: WizardState): WslView {
  if (!isWindows(d.os)) return "not_applicable";
  if (d.wsl === "ready") return "ready";
  return s.wsl_reboot_pending ? "restart" : "enable";
}

/** The progress bar's percentage, or undefined for an unknown length. */
export function percent(p: Progress | null): number | undefined {
  return p && p.total && p.total > 0 && p.done !== null ? Math.min(100, Math.round((p.done / p.total) * 100)) : undefined;
}

export function formatBytes(n: number): string {
  if (n >= 1024 ** 3) return `${(n / 1024 ** 3).toFixed(1)} GB`;
  if (n >= 1024 ** 2) return `${Math.round(n / 1024 ** 2)} MB`;
  return `${Math.round(n / 1024)} KB`;
}
