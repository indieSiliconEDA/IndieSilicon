// What the flow commands send (app/src-tauri/src/flow.rs, crates/indie-flow). The fixtures in
// ./fixtures are written by the Rust tests, so a change to a Rust type fails on one side or the other.

import type { Diagnostic } from "../../ipc/index.ts";

export type StepState = "pending" | "running" | "ok" | "warn" | "fail" | "skipped";

export interface StepInfo {
  id: string;
  name: string;
  optional: boolean;
  description: string;
}

/** The numeric metrics of a step or of the whole run; well-known keys only (`FlowMetrics::KEYS`). */
export type Metrics = Record<string, number>;

export type FlowEvent =
  | { event: "flow_started"; flow: string; run_dir: string; steps: StepInfo[] }
  | { event: "step_started"; id: string }
  | { event: "step_log"; id: string; line: string }
  | { event: "step_finished"; id: string; state: StepState; duration_ms: number; metrics: Metrics }
  | { event: "diagnostic"; id: string; diagnostic: Diagnostic }
  | { event: "artifact"; id: string; kind: string; path: string }
  | { event: "flow_finished"; ok: boolean; cancelled: boolean; summary: string };

export interface FlowEventPayload {
  run_id: string;
  event: FlowEvent;
}

/** `PdkClass` as Rust serialises it. */
export type PdkClass = "Fab" | "FabExperimental" | "Learning";

export interface FlowInfo {
  flow: string;
  pdk: string | null;
  pdk_class: PdkClass | null;
  /** The banner the PDK class requires; null for a Fab PDK. */
  banner: string | null;
  manufacturable: boolean;
  steps: StepInfo[];
  /** Why there is nothing to run (no [pdk], engine not available yet). */
  note: string | null;
}

/** What `flow_run` returns (the parts the page uses). */
export interface FlowResult {
  flow: string;
  pdk: string;
  ok: boolean;
  cancelled: boolean;
  summary: string;
  run_dir: string;
  duration_ms: number;
}

export type RunStatus = "ok" | "failed" | "cancelled" | "incomplete" | "corrupt";

export interface RunEntry {
  op: string;
  name: string;
  dir: string;
  status: RunStatus;
  started: string | null;
  duration_ms: number | null;
  summary: string;
  errors: number;
  warnings: number;
  problem: string | null;
}

export type Judgement = "improved" | "regressed" | "unchanged" | "changed" | "added" | "removed";

export interface MetricDelta {
  key: string;
  a: unknown;
  b: unknown;
  delta: number | null;
  pct: number | null;
  unit: string;
  judgement: Judgement;
}

export interface RunRef {
  id: string;
  status: RunStatus;
  started: string | null;
  summary: string;
}

export interface RunDiff {
  a: RunRef;
  b: RunRef;
  status_changed: boolean;
  metrics: MetricDelta[];
}
