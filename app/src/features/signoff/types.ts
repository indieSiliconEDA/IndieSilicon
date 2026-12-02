// Types of the signoff page. They mirror `app/src-tauri/src/signoff.rs` (`SignoffReport`), whose
// `checks` are `indie_signoff::Check` (ADR-013). `details` is free-form per kind; the shapes the
// page reads are documented in `docs/status/7A-signoff-parsers.md` and read defensively in model.ts.

export type CheckKind = "sta" | "drc" | "lvs" | "antenna" | "ir_drop" | "power" | "max_slew_cap_fanout" | "precheck";
export type CheckStatus = "pass" | "fail" | "not_run";

export interface Check {
  kind: CheckKind;
  /** The STA corner or the DRC deck. */
  scope?: string;
  status: CheckStatus;
  summary: string;
  details: unknown;
  source_reports: string[];
}

export interface SignoffReport {
  run_dir: string;
  pdk: string;
  pdk_class: string;
  /** False for learning PDKs: the page never claims readiness then. */
  manufacturable: boolean;
  ready: boolean;
  blockers: string[];
  notes: string[];
  checks: Check[];
}

export const KINDS: readonly CheckKind[] = ["sta", "drc", "lvs", "antenna", "max_slew_cap_fanout", "ir_drop", "power", "precheck"];

export const KIND_LABEL: Record<CheckKind, string> = {
  sta: "Timing (STA)",
  drc: "DRC",
  lvs: "LVS",
  antenna: "Antenna",
  max_slew_cap_fanout: "Max slew/cap/fanout",
  ir_drop: "IR drop",
  power: "Power",
  precheck: "Shuttle precheck",
};

/** A DRC marker box `[x1, y1, x2, y2]` in microns. */
export type Box = [number, number, number, number];
