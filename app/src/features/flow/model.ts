// The pure part of the flow page: folding streamed events into per-step state, the labels of the
// metrics, and the graph layout. No React, no store, no Tauri.

import type { Diagnostic } from "../../ipc/index.ts";
import type { FlowEvent, Metrics, StepInfo, StepState } from "./types.ts";

/** Log lines kept per step; the whole log is in the run directory. */
export const MAX_LOG = 5000;
const MAX_DIAGNOSTICS = 200;

export interface StepNode {
  state: StepState;
  durationMs: number | null;
  metrics: Metrics;
  log: string[];
  /** Lines dropped from the front to stay under MAX_LOG. */
  logDropped: number;
  diagnostics: Diagnostic[];
  artifacts: Array<{ kind: string; path: string }>;
}

/** What one run was asked to do: step ids, like `FlowRequest`. */
export interface RunSpec {
  from: string | null;
  to: string | null;
  skip: string[];
}

export interface Outcome {
  ok: boolean;
  cancelled: boolean;
  summary: string;
}

export interface FlowModel {
  steps: StepInfo[];
  nodes: Record<string, StepNode>;
  /** The run in progress or the last one; null before the first. */
  spec: RunSpec | null;
  runDir: string | null;
  outcome: Outcome | null;
}

export const freshNode = (): StepNode => ({ state: "pending", durationMs: null, metrics: {}, log: [], logDropped: 0, diagnostics: [], artifacts: [] });

export function emptyModel(steps: StepInfo[] = []): FlowModel {
  return { steps, nodes: Object.fromEntries(steps.map((s) => [s.id, freshNode()])), spec: null, runDir: null, outcome: null };
}

/** Index range `[from, to]` of the steps a spec runs (or skips by choice). Unknown ids give the whole flow. */
function range(steps: StepInfo[], spec: RunSpec): [number, number] {
  const from = spec.from ? steps.findIndex((s) => s.id === spec.from) : 0;
  const to = spec.to ? steps.findIndex((s) => s.id === spec.to) : steps.length - 1;
  return [from < 0 ? 0 : from, to < 0 ? steps.length - 1 : to];
}

/**
 * A run starts: the steps it will touch go back to pending. Steps before `from` keep their state
 * (their results are reused from the earlier run) and steps after `to` keep theirs too, so "rerun
 * from CTS" changes only the nodes from CTS on.
 */
export function startRun(model: FlowModel, spec: RunSpec): FlowModel {
  const [lo, hi] = range(model.steps, spec);
  const nodes = { ...model.nodes };
  model.steps.forEach((s, i) => {
    if (i >= lo && i <= hi) nodes[s.id] = freshNode();
  });
  return { ...model, nodes, spec, outcome: null };
}

/** True when events for `id` change the page: it is inside the range the run covers. */
function covered(steps: StepInfo[], spec: RunSpec | null, id: string): boolean {
  if (!spec) return true;
  const [lo, hi] = range(steps, spec);
  const i = steps.findIndex((s) => s.id === id);
  return i >= lo && i <= hi;
}

/**
 * Applies a batch of events. Events of steps outside the run's range (reused or after `to`) are
 * ignored, so their nodes keep what the earlier run left. One copy per touched node and batch, so a
 * chatty step costs O(lines), not O(lines squared).
 */
export function applyEvents(model: FlowModel, events: FlowEvent[]): FlowModel {
  let steps = model.steps;
  let nodes = { ...model.nodes };
  let runDir = model.runDir;
  let outcome = model.outcome;
  const copied = new Set<string>();
  const touch = (id: string): StepNode | null => {
    if (!covered(steps, model.spec, id)) return null;
    if (!copied.has(id)) {
      const n = nodes[id] ?? freshNode();
      nodes[id] = { ...n, log: n.log.slice(), diagnostics: n.diagnostics.slice(), artifacts: n.artifacts.slice() };
      copied.add(id);
    }
    return nodes[id]!;
  };

  for (const ev of events) {
    switch (ev.event) {
      case "flow_started":
        runDir = ev.run_dir;
        outcome = null;
        if (steps.length === 0 || steps.map((s) => s.id).join("\0") !== ev.steps.map((s) => s.id).join("\0")) {
          // The flow knows better than the page which steps exist: redraw, keeping nothing stale.
          steps = ev.steps;
          nodes = Object.fromEntries(steps.map((s) => [s.id, nodes[s.id] ?? freshNode()]));
          copied.clear();
        }
        break;
      case "step_started": {
        const n = touch(ev.id);
        if (n) n.state = "running";
        break;
      }
      case "step_log": {
        const n = touch(ev.id);
        if (!n) break;
        n.log.push(ev.line);
        if (n.log.length > MAX_LOG) {
          const extra = n.log.length - MAX_LOG;
          n.log.splice(0, extra);
          n.logDropped += extra;
        }
        break;
      }
      case "step_finished": {
        const n = touch(ev.id);
        if (!n) break;
        n.state = ev.state;
        n.durationMs = ev.duration_ms;
        n.metrics = ev.metrics;
        break;
      }
      case "diagnostic": {
        const n = touch(ev.id);
        if (n && n.diagnostics.length < MAX_DIAGNOSTICS) n.diagnostics.push(ev.diagnostic);
        break;
      }
      case "artifact": {
        const n = touch(ev.id);
        if (n) n.artifacts.push({ kind: ev.kind, path: ev.path });
        break;
      }
      case "flow_finished":
        outcome = { ok: ev.ok, cancelled: ev.cancelled, summary: ev.summary };
        break;
    }
  }
  return { ...model, steps, nodes, runDir, outcome };
}

// ---- display -----------------------------------------------------------------------------

/** Labels and units of `FlowMetrics::KEYS`, in display order. */
export const METRIC_LABELS: Array<{ key: string; label: string; unit: string }> = [
  { key: "area_um2", label: "Area", unit: "um2" },
  { key: "util_pct", label: "Utilisation", unit: "%" },
  { key: "wns_ns", label: "Setup slack (WNS)", unit: "ns" },
  { key: "tns_ns", label: "Total setup slack (TNS)", unit: "ns" },
  { key: "whs_ns", label: "Hold slack (WHS)", unit: "ns" },
  { key: "wirelength_um", label: "Wirelength", unit: "um" },
  { key: "drc_count", label: "DRC violations", unit: "" },
  { key: "antenna_violations", label: "Antenna violations", unit: "" },
  { key: "power_mw", label: "Power", unit: "mW" },
  { key: "ir_drop_mv", label: "IR drop", unit: "mV" },
];

export function metricLabel(key: string): string {
  return METRIC_LABELS.find((m) => m.key === key)?.label ?? key;
}

export function metricUnit(key: string): string {
  return METRIC_LABELS.find((m) => m.key === key)?.unit ?? "";
}

export function formatNumber(v: number): string {
  if (Number.isInteger(v)) return String(v);
  return Math.abs(v) >= 100 ? v.toFixed(0) : String(Number(v.toPrecision(3)));
}

/** The one or two metrics a node shows, as `Label value unit`. */
export function keyMetrics(m: Metrics): string[] {
  return METRIC_LABELS.filter((x) => m[x.key] !== undefined)
    .slice(0, 2)
    .map((x) => `${x.label.replace(/ \(.*\)$/, "")} ${formatNumber(m[x.key]!)}${x.unit ? " " + x.unit : ""}`);
}

export function formatDuration(ms: number | null): string {
  if (ms === null) return "";
  if (ms < 1000) return `${ms} ms`;
  const s = ms / 1000;
  if (s < 60) return `${s.toFixed(1)} s`;
  return `${Math.floor(s / 60)} min ${Math.round(s % 60)} s`;
}

export const STATE_LABEL: Record<StepState, string> = {
  pending: "pending",
  running: "running",
  ok: "done",
  warn: "warnings",
  fail: "failed",
  skipped: "skipped",
};

// ---- graph layout ------------------------------------------------------------------------

export const NODE_W = 196;
export const NODE_H = 92;
const GAP_X = 44;
const GAP_Y = 56;

export interface Placed {
  id: string;
  x: number;
  y: number;
  /** Handle sides of the edge from the previous step to this one. */
  from: "left" | "right" | "top";
  /** Which side of this node the edge to the next step leaves from. */
  to: "left" | "right" | "bottom";
}

/**
 * Steps in order along rows that alternate direction (a snake), so every edge is short even for
 * LibreLane's 80 steps. `columns` steps per row.
 */
export function layout(steps: StepInfo[], columns = 5): Placed[] {
  return steps.map((s, i) => {
    const row = Math.floor(i / columns);
    const col = i % columns;
    const rtl = row % 2 === 1;
    const x = (rtl ? columns - 1 - col : col) * (NODE_W + GAP_X);
    const first = col === 0;
    const last = col === columns - 1 || i === steps.length - 1;
    return {
      id: s.id,
      x,
      y: row * (NODE_H + GAP_Y),
      from: first && i > 0 ? "top" : rtl ? "right" : "left",
      to: last && i < steps.length - 1 ? "bottom" : rtl ? "left" : "right",
    };
  });
}
