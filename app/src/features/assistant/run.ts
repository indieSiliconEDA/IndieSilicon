// The autopilot run as the panel shows it: a pure reducer over the core's event stream (no React, no Tauri, so it
// is tested directly), plus the few words the UI adds for a stop. The pipeline itself is core code; nothing here
// decides what runs next.

import type { AutopilotPayload, Budget, Decision, Outcome, PdkKind, ProposalBatch, RunNextStep, Step, StopReason } from "./types.ts";

export type StepState = "pending" | "running" | "ok" | "failed" | "skipped";

export interface StepView {
  step: Step;
  state: StepState;
  /** How many times it started (a repair restarts the pipeline at lint). */
  attempts: number;
  summary: string;
  runDir: string | null;
  startedMs: number | null;
  durationMs: number | null;
}

export interface BatchView {
  batch: number;
  files: string[];
  decision: Decision | null;
  automatic: boolean;
}

export type Phase = "idle" | "starting" | "running" | "awaiting_approval" | "finished";

export interface RunState {
  id: number | null;
  phase: Phase;
  startedMs: number | null;
  endedMs: number | null;
  prompt: string | null;
  provider: string;
  model: string;
  approveAll: boolean;
  pdk: string | null;
  pdkKind: PdkKind | null;
  budget: Budget | null;
  steps: StepView[];
  /** The batch the run waits on, with its files and diffs. */
  pending: ProposalBatch | null;
  batches: BatchView[];
  repair: { step: Step; n: number; of: number } | null;
  /** The model is being asked (writing or repairing). */
  asking: { purpose: string; step: Step | null } | null;
  stepRuns: number;
  repairs: number;
  tokens: number;
  modelMs: number;
  /** Files the engine refused from the model (path and why). */
  refused: string[];
  stop: { reason: StopReason; step: Step | null; message: string } | null;
  finished: { outcome: Outcome; report: string; report_paths: string[]; next_step: RunNextStep | null } | null;
  error: string | null;
}

export const idleRun = (): RunState => ({
  id: null,
  phase: "idle",
  startedMs: null,
  endedMs: null,
  prompt: null,
  provider: "",
  model: "",
  approveAll: false,
  pdk: null,
  pdkKind: null,
  budget: null,
  steps: [],
  pending: null,
  batches: [],
  repair: null,
  asking: null,
  stepRuns: 0,
  repairs: 0,
  tokens: 0,
  modelMs: 0,
  refused: [],
  stop: null,
  finished: null,
  error: null,
});

export const startingRun = (): RunState => ({ ...idleRun(), phase: "starting" });

function mapStep(steps: StepView[], step: Step, fn: (s: StepView) => StepView): StepView[] {
  return steps.map((s) => (s.step === step ? fn(s) : s));
}

/** Folds one event of the run into the view. Events of another run are ignored. */
export function reduceRun(state: RunState, payload: AutopilotPayload): RunState {
  const e = payload.event;
  if (e.type === "started") {
    return {
      ...idleRun(),
      id: payload.run,
      phase: "running",
      startedMs: payload.ts_ms,
      prompt: e.prompt,
      provider: e.provider,
      model: e.model,
      approveAll: e.approve_all,
      pdk: e.pdk,
      pdkKind: e.pdk_kind,
      budget: e.budget,
      steps: e.steps.map((step) => ({ step, state: "pending", attempts: 0, summary: "", runDir: null, startedMs: null, durationMs: null })),
    };
  }
  if (state.id !== null && payload.run !== state.id) return state;
  const base = state.id === null ? { ...state, id: payload.run } : state;
  switch (e.type) {
    case "step_started":
      return {
        ...base,
        phase: "running",
        asking: null,
        stepRuns: base.stepRuns + 1,
        steps: mapStep(base.steps, e.step, (s) => ({ ...s, state: "running", attempts: e.attempt, summary: "", startedMs: payload.ts_ms, durationMs: null })),
      };
    case "step_finished":
      return {
        ...base,
        steps: mapStep(base.steps, e.step, (s) => ({ ...s, state: e.skipped ? "skipped" : e.ok ? "ok" : "failed", summary: e.summary, runDir: e.run_dir, durationMs: e.duration_ms })),
      };
    case "model_request":
      return { ...base, phase: "running", asking: { purpose: e.purpose, step: e.step } };
    case "model_response":
      return {
        ...base,
        asking: null,
        tokens: base.tokens + e.input_tokens + e.output_tokens,
        modelMs: base.modelMs + e.duration_ms,
        refused: [...base.refused, ...e.rejected],
      };
    case "proposal_batch": {
      const { type: _type, ...batch } = e;
      return {
        ...base,
        phase: "awaiting_approval",
        pending: batch,
        batches: [...base.batches, { batch: e.batch, files: e.files.map((f) => f.path), decision: null, automatic: false }],
      };
    }
    case "approval":
      return {
        ...base,
        phase: "running",
        pending: base.pending?.batch === e.batch ? null : base.pending,
        batches: base.batches.map((b) => (b.batch === e.batch ? { ...b, decision: e.decision, automatic: e.automatic } : b)),
      };
    case "repair_attempt":
      return { ...base, repairs: base.repairs + 1, repair: { step: e.step, n: e.n, of: e.of } };
    case "stopped":
      return { ...base, stop: { reason: e.reason, step: e.step, message: e.message }, pending: null, asking: null };
    case "finished":
      return {
        ...base,
        phase: "finished",
        endedMs: payload.ts_ms,
        pending: null,
        asking: null,
        steps: base.steps.map((s) => (s.state === "running" ? { ...s, state: "failed" } : s)),
        finished: { outcome: e.outcome, report: e.report, report_paths: e.report_paths, next_step: e.next_step },
      };
    case "error":
      return { ...base, phase: "finished", endedMs: payload.ts_ms, error: e.message, pending: null, asking: null };
  }
}

/** Words for the step: the state icon in the UI carries the same meaning. */
export const STEP_WORD: Record<StepState, string> = { pending: "waiting", running: "running", ok: "passed", failed: "failed", skipped: "skipped" };

export const STEP_LABEL: Record<Step, string> = { lint: "Lint", sim: "Simulation", formal: "Formal", synth: "Synthesis", flow: "Flow", signoff: "Signoff" };

/** `1m 05s` / `12s`. */
export function elapsed(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  return s >= 60 ? `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, "0")}s` : `${s}s`;
}

/** What the person can do after the run stopped. The run's own message says what happened. */
export function nextAction(reason: StopReason, step: Step | null): string {
  switch (reason) {
    case "repair_limit":
      return "Open the log of the failing step and fix the files yourself, or raise autopilot_max_repairs under [agent] in indie.toml, then run again.";
    case "max_steps":
      return "Raise autopilot_max_steps under [agent] in indie.toml, or ask for something smaller, then run again.";
    case "max_model_time":
      return "Raise autopilot_max_minutes under [agent] in indie.toml, use a faster model, or ask for something smaller.";
    case "max_tokens":
      return "Raise autopilot_max_tokens under [agent] in indie.toml, or ask for something smaller.";
    case "step_failed":
      return step === "flow" || step === "signoff"
        ? `The ${step} step needs a configuration choice, not a code change: open its log, adjust the flow settings, then run again.`
        : "Open the log of the failed step, fix the cause, then run again.";
    case "no_proposal":
      return "The model proposed no files. Describe the block in more detail, or pick a larger model, then run again.";
    case "waiting_for_approval":
      return "Nothing was written. Run again and decide on the proposed files.";
    case "rejected":
      return "You rejected the proposal, so nothing was written. Describe what you want differently and run again.";
    case "cancelled":
      return "Stopped. Files you approved earlier stay on disk; nothing else was written.";
    case "model_error":
      return "The model did not answer. If the message says the model is gone or unknown, choose another one in the model picker; then run again.";
    case "apply_failed":
    case "step_error":
    case "setup":
      return "Read the message above, fix the cause, then run again.";
  }
}

/** Budget lines for the panel: used and allowed. */
export function budgetRows(run: RunState): { label: string; used: string; max: string }[] {
  const b = run.budget;
  if (!b) return [];
  return [
    { label: "Steps", used: String(run.stepRuns), max: String(b.max_steps) },
    { label: "Repairs per step", used: String(run.repair?.n ?? 0), max: String(b.max_repairs) },
    { label: "Model time", used: elapsed(run.modelMs), max: elapsed(b.max_model_secs * 1000) },
    { label: "Tokens", used: run.tokens.toLocaleString("en-US"), max: b.max_tokens.toLocaleString("en-US") },
  ];
}
