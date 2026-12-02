// Pure helpers of the signoff page: grouping, the verdict shown in the banner, and defensive
// readers for the free-form `details` of each check kind (shapes: docs/status/7A-signoff-parsers.md).

import { KINDS } from "./types.ts";
import type { Box, Check, CheckKind, CheckStatus, SignoffReport } from "./types.ts";

type Obj = Record<string, unknown>;
const obj = (v: unknown): Obj => (typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Obj) : {});
const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);
const num = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);
const text = (v: unknown): string => (typeof v === "string" ? v : "");

export function checkLabel(c: Pick<Check, "scope">, kindLabel: string): string {
  return c.scope ? `${kindLabel} (${c.scope})` : kindLabel;
}

/** Fail beats not run beats pass: a card is green only when every check of the kind passed. */
export function worstStatus(checks: Check[]): CheckStatus {
  if (checks.some((c) => c.status === "fail")) return "fail";
  if (checks.some((c) => c.status === "not_run")) return "not_run";
  return "pass";
}

export interface Group {
  kind: CheckKind;
  checks: Check[];
  status: CheckStatus;
}

/** One group per kind that has checks, in display order. */
export function groupChecks(report: SignoffReport): Group[] {
  return KINDS.flatMap((kind) => {
    const checks = report.checks.filter((c) => c.kind === kind);
    return checks.length > 0 ? [{ kind, checks, status: worstStatus(checks) }] : [];
  });
}

/** `learning`: never ready, whatever the checks say. `ready` only when the core gate says so. */
export type Verdict = "ready" | "not_ready" | "learning";

export function verdictOf(report: SignoffReport): Verdict {
  if (!report.manufacturable) return "learning";
  return report.ready ? "ready" : "not_ready";
}

/** The check to show in the drill-down of a group: the chosen scope, else the first one that did not pass. */
export function activeCheck(group: Group, scope: string | undefined): Check {
  return group.checks.find((c) => c.scope === scope) ?? group.checks.find((c) => c.status !== "pass") ?? group.checks[0]!;
}

// ---- timing ----------------------------------------------------------------------------

export interface Stage {
  pin: string;
  cell: string;
  edge: string;
  fanout: number | null;
  delay_ns: number | null;
  arrival_ns: number | null;
}

export interface TimingPath {
  startpoint: string;
  endpoint: string;
  group: string;
  slack_ns: number | null;
  met: boolean;
  stages: Stage[];
}

export type Mode = "setup" | "hold";

export function staSummary(check: Check, mode: Mode): { worst: number | null; tns: number | null; violations: number | null } {
  const m = obj(obj(check.details)[mode]);
  return { worst: num(m["worst_slack_ns"]), tns: num(m["tns_ns"]), violations: num(m["violating_endpoints"]) };
}

export function staPaths(check: Check, mode: Mode): TimingPath[] {
  return list(obj(obj(check.details)[mode])["worst_paths"]).map((p) => {
    const o = obj(p);
    return {
      startpoint: text(o["startpoint"]),
      endpoint: text(o["endpoint"]),
      group: text(o["group"]),
      slack_ns: num(o["slack_ns"]),
      met: o["met"] === true,
      stages: list(o["stages"]).map((s) => {
        const x = obj(s);
        return { pin: text(x["pin"]), cell: text(x["cell"]), edge: text(x["edge"]), fanout: num(x["fanout"]), delay_ns: num(x["delay_ns"]), arrival_ns: num(x["arrival_ns"]) };
      }),
    };
  });
}

// ---- DRC, LVS, antenna ------------------------------------------------------------------

export interface DrcRule {
  rule: string;
  description: string;
  count: number;
  locations: Box[];
}

export function drcRules(check: Check): DrcRule[] {
  return list(obj(check.details)["rules"]).map((r) => {
    const o = obj(r);
    const locations = list(o["locations"]).filter((b): b is Box => Array.isArray(b) && b.length === 4 && b.every((n) => typeof n === "number"));
    return { rule: text(o["rule"]), description: text(o["description"]), count: num(o["count"]) ?? locations.length, locations };
  });
}

export interface LvsView {
  result: string;
  devices: { layout: number; schematic: number } | null;
  nets: { layout: number; schematic: number } | null;
  mismatches: string[];
}

export function lvsView(check: Check): LvsView {
  const d = obj(check.details);
  const pair = (v: unknown) => {
    const o = obj(v);
    const layout = num(o["layout"]);
    const schematic = num(o["schematic"]);
    return layout === null || schematic === null ? null : { layout, schematic };
  };
  return { result: text(d["result"]), devices: pair(d["devices"]), nets: pair(d["nets"]), mismatches: list(d["top_mismatches"]).map(text) };
}

export interface AntennaViolation {
  net: string;
  pin: string;
  layer: string;
  partial_ratio: number | null;
  required_ratio: number | null;
}

export function antennaWorst(check: Check): AntennaViolation[] {
  return list(obj(check.details)["worst"]).map((v) => {
    const o = obj(v);
    return { net: text(o["net"]), pin: text(o["pin"]), layer: text(o["layer"]), partial_ratio: num(o["partial_ratio"]), required_ratio: num(o["required_ratio"]) };
  });
}

// ---- slew/cap/fanout, IR drop, power ----------------------------------------------------

export interface CornerRules {
  corner: string;
  slew: number;
  cap: number;
  fanout: number;
}

export function cornerRules(check: Check): CornerRules[] {
  return list(obj(check.details)["corners"]).map((c) => {
    const o = obj(c);
    return { corner: text(o["corner"]), slew: num(o["max_slew"]) ?? 0, cap: num(o["max_cap"]) ?? 0, fanout: num(o["max_fanout"]) ?? 0 };
  });
}

export interface NetDrop {
  net: string;
  corner: string;
  supply_v: number | null;
  worst_drop_v: number | null;
  percent: number | null;
}

export function irNets(check: Check): { limit: number | null; nets: NetDrop[] } {
  const d = obj(check.details);
  return {
    limit: num(d["limit_percent"]),
    nets: list(d["nets"]).map((n) => {
      const o = obj(n);
      return { net: text(o["net"]), corner: text(o["corner"]), supply_v: num(o["supply_v"]), worst_drop_v: num(o["worst_drop_v"]), percent: num(o["percent"]) };
    }),
  };
}

export interface PowerView {
  corner: string;
  total_w: number | null;
  internal_w: number | null;
  switching_w: number | null;
  leakage_w: number | null;
  groups: { name: string; total_w: number | null }[];
  corners: { name: string; total_w: number | null }[];
}

export function powerView(check: Check): PowerView {
  const d = obj(check.details);
  const rows = (v: unknown, key: string) => list(v).map((g) => ({ name: text(obj(g)[key]), total_w: num(obj(g)["total_w"]) }));
  return {
    corner: text(d["corner"]),
    total_w: num(d["total_w"]),
    internal_w: num(d["internal_w"]),
    switching_w: num(d["switching_w"]),
    leakage_w: num(d["leakage_w"]),
    groups: rows(d["groups"], "group"),
    corners: rows(d["corners"], "corner"),
  };
}

// ---- formatting -------------------------------------------------------------------------

export const fmt = (n: number | null, digits = 3): string => (n === null ? "-" : n.toFixed(digits));

/** Watts with a unit that keeps the number readable. */
export function fmtPower(w: number | null): string {
  if (w === null) return "-";
  const a = Math.abs(w);
  if (a >= 1) return `${w.toFixed(3)} W`;
  if (a >= 1e-3) return `${(w * 1e3).toFixed(3)} mW`;
  if (a >= 1e-6) return `${(w * 1e6).toFixed(3)} uW`;
  return `${(w * 1e9).toFixed(3)} nW`;
}

export const fmtBox = (b: Box): string => `(${b[0]}, ${b[1]}) to (${b[2]}, ${b[3]})`;
