import { KINDS } from "./types.ts";
import type { Check, CheckKind, CheckStatus, SignoffReport } from "./types.ts";

const STATUSES: readonly CheckStatus[] = ["pass", "fail", "not_run"];

function strings(v: unknown, what: string): string[] {
  if (!Array.isArray(v) || !v.every((x) => typeof x === "string")) throw new Error(`signoff: ${what} is not a list of strings`);
  return v as string[];
}

function parseCheck(v: unknown, i: number): Check {
  const o = v as Record<string, unknown>;
  if (typeof o !== "object" || o === null) throw new Error(`signoff.checks[${i}]: not an object`);
  if (!KINDS.includes(o["kind"] as CheckKind)) throw new Error(`signoff.checks[${i}]: unknown kind ${String(o["kind"])}`);
  if (!STATUSES.includes(o["status"] as CheckStatus)) throw new Error(`signoff.checks[${i}]: unknown status ${String(o["status"])}`);
  if (typeof o["summary"] !== "string") throw new Error(`signoff.checks[${i}]: no summary`);
  if (o["scope"] !== undefined && typeof o["scope"] !== "string") throw new Error(`signoff.checks[${i}]: bad scope`);
  const check: Check = {
    kind: o["kind"] as CheckKind,
    status: o["status"] as CheckStatus,
    summary: o["summary"],
    details: o["details"] ?? null,
    source_reports: strings(o["source_reports"] ?? [], `checks[${i}].source_reports`),
  };
  if (typeof o["scope"] === "string") check.scope = o["scope"];
  return check;
}

export function parseReport(v: unknown): SignoffReport {
  const o = v as Record<string, unknown>;
  if (typeof o !== "object" || o === null) throw new Error("signoff: unexpected response");
  for (const k of ["run_dir", "pdk", "pdk_class"]) if (typeof o[k] !== "string") throw new Error(`signoff: ${k} is not a string`);
  for (const k of ["manufacturable", "ready"]) if (typeof o[k] !== "boolean") throw new Error(`signoff: ${k} is not a boolean`);
  if (!Array.isArray(o["checks"])) throw new Error("signoff: checks is not a list");
  return {
    run_dir: o["run_dir"] as string,
    pdk: o["pdk"] as string,
    pdk_class: o["pdk_class"] as string,
    manufacturable: o["manufacturable"] as boolean,
    ready: o["ready"] as boolean,
    blockers: strings(o["blockers"], "blockers"),
    notes: strings(o["notes"], "notes"),
    checks: o["checks"].map(parseCheck),
  };
}
