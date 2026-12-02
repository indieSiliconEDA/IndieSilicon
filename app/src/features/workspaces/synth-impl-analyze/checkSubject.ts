// What the Analyze inspector says about one check: a few facts and the top issues, taken from the
// readers the signoff page already uses (signoff/model.ts). Nothing is computed here beyond picking
// the first few rows; no readiness wording (rule 5).

import { antennaWorst, cornerRules, drcRules, fmt, fmtPower, irNets, lvsView, powerView, staPaths, staSummary } from "../../signoff/model.ts";
import type { Box, Check } from "../../signoff/types.ts";

export const TOP = 3;

export interface CheckFacts {
  facts: { label: string; value: string }[];
  issues: string[];
}

export function checkFacts(check: Check): CheckFacts {
  switch (check.kind) {
    case "sta": {
      const facts: CheckFacts["facts"] = [];
      for (const mode of ["setup", "hold"] as const) {
        const s = staSummary(check, mode);
        if (s.worst === null && s.violations === null) continue;
        const name = mode === "setup" ? "Setup" : "Hold";
        facts.push({ label: `${name} worst slack`, value: `${fmt(s.worst, 4)} ns` }, { label: `${name} violating endpoints`, value: String(s.violations ?? "-") });
      }
      const issues = (["setup", "hold"] as const).flatMap((mode) => staPaths(check, mode).filter((p) => !p.met).slice(0, TOP).map((p) => `${mode} path to ${p.endpoint}: ${fmt(p.slack_ns, 4)} ns`));
      return { facts, issues: issues.slice(0, TOP) };
    }
    case "drc": {
      const rules = drcRules(check);
      return { facts: [{ label: "Rules violated", value: String(rules.length) }], issues: rules.slice(0, TOP).map((r) => `${r.rule}: ${r.count}${r.description ? ` (${r.description})` : ""}`) };
    }
    case "lvs": {
      const v = lvsView(check);
      return { facts: [{ label: "Result", value: v.result || "-" }], issues: v.mismatches.slice(0, TOP) };
    }
    case "antenna":
      return { facts: [], issues: antennaWorst(check).slice(0, TOP).map((a) => `${a.net} on ${a.layer} (${fmt(a.partial_ratio, 1)} of ${fmt(a.required_ratio, 1)})`) };
    case "max_slew_cap_fanout":
      return { facts: [], issues: cornerRules(check).filter((c) => c.slew + c.cap + c.fanout > 0).slice(0, TOP).map((c) => `${c.corner}: ${c.slew} slew, ${c.cap} cap, ${c.fanout} fanout`) };
    case "ir_drop": {
      const { limit, nets } = irNets(check);
      return { facts: limit === null ? [] : [{ label: "Limit", value: `${limit} %` }], issues: nets.slice(0, TOP).map((n) => `${n.net} (${n.corner}): ${fmt(n.percent, 2)} %`) };
    }
    case "power": {
      const p = powerView(check);
      return {
        facts: [
          { label: "Total", value: fmtPower(p.total_w) },
          { label: "Internal", value: fmtPower(p.internal_w) },
          { label: "Switching", value: fmtPower(p.switching_w) },
          { label: "Leakage", value: fmtPower(p.leakage_w) },
        ],
        issues: [],
      };
    }
    default:
      return { facts: [], issues: [] };
  }
}

export type LayoutTarget = { kind: "drc"; rule: string; box: Box } | { kind: "path"; pins: string[] };

/** What "Show in layout" would show for this check, or null when the check has nothing to point at. */
export function layoutTarget(check: Check): LayoutTarget | null {
  if (check.kind === "drc") {
    const rule = drcRules(check).find((r) => r.locations.length > 0);
    return rule ? { kind: "drc", rule: rule.rule, box: rule.locations[0]! } : null;
  }
  if (check.kind === "sta") {
    const path = staPaths(check, "setup")[0] ?? staPaths(check, "hold")[0];
    return path && path.stages.length > 0 ? { kind: "path", pins: path.stages.map((s) => s.pin) } : null;
  }
  return null;
}
