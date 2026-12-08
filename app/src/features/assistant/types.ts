// Types of the assistant screens' backend. They mirror `app/src-tauri/src/assistant.rs`, `indie-model` and
// `indie_core::autopilot`; the fixtures in `fixtures/` are written by a Rust test and parsed by `parse.ts`
// in a vitest test, so the two sides cannot drift apart unnoticed.

// ---- model status (indie_model::status) ----

export type ModelState = "ollama_missing" | "ollama_not_running" | "model_missing" | "model_needs_context" | "ready" | "endpoint_not_allowed";

export interface NextStep {
  message: string;
  url?: string;
  /** `open_url`, `start_ollama`, `pull` or `prepare`. */
  action?: string;
  /** The model the action applies to. */
  tag?: string;
}

export interface StoreInfo {
  path: string;
  /** `OLLAMA_MODELS` or `default`. */
  source: string;
  free_bytes?: number | null;
  total_bytes?: number | null;
}

export interface ContextInfo {
  tokens: number;
  source: "requested" | "loaded" | "modelfile" | "env" | "assumed_default";
  sufficient: boolean;
  model_max?: number | null;
}

export interface LocalStatus {
  state: ModelState;
  ollama_installed: boolean;
  ollama_path?: string;
  running: boolean;
  base_url: string;
  configured_model: string;
  models: string[];
  store: StoreInfo;
  context?: ContextInfo;
  next_step: NextStep;
}

/** Who answers (`provider`, `model`) and the local setup. The API key never appears. */
export interface ModelStatus {
  provider: "claude" | "local";
  model: string;
  claude_model: string;
  claude_configured: boolean;
  allow_remote: boolean;
  local: LocalStatus;
  /** This computer's Ollama, when `local` is a remote server. */
  ollama?: LocalStatus;
}

// ---- catalog and recommendation (indie_model::catalog, hardware) ----

export interface CatalogModel {
  id: string;
  name: string;
  tag: string;
  size_bytes: number;
  ram_gb: number;
  vram_gb: number;
  licence_id: string;
  licence_class: "permissive" | "non-commercial";
  licence_url: string;
  tested: boolean;
  notes: string;
  /** The label the picker shows: `Apache-2.0` or `Qwen-Research licence: non-commercial`. */
  licence_label: string;
}

export interface Catalog {
  checked: string;
  default_family: string;
  models: CatalogModel[];
}

export interface Hardware {
  total_ram_bytes: number;
  free_ram_bytes: number;
  gpu_name?: string | null;
  gpu_vram_mib?: number | null;
}

export interface Recommendation {
  tag: string;
  name: string;
  reason: string;
  /** The other catalog models and whether this machine has the memory they ask for. */
  alternatives: { tag: string; fits: boolean }[];
}

export interface RecommendView {
  hardware: Hardware;
  recommendation: Recommendation;
}

// ---- download (indie_model::pull) ----

export interface PullEvent {
  status: string;
  digest?: string;
  bytes_done: number;
  bytes_total: number;
  percent?: number;
  bytes_per_sec?: number;
  finished: boolean;
}

export type PullResult =
  | { result: "done"; tag: string; bytes: number }
  | { result: "cancelled"; tag: string; message: string }
  | { result: "licence_not_accepted"; tag: string; licence_id: string; licence_label: string; licence_url: string; message: string }
  | { result: "not_enough_disk"; tag: string; need_bytes: number; free_bytes: number; store: string; message: string }
  | { result: "unknown_model"; tag: string; message: string }
  | { result: "not_allowed"; message: string }
  | { result: "failed"; message: string };

/** What the `indie:model-pull` event carries. */
export type PullPayload = { type: "progress"; tag: string; event: PullEvent } | { type: "result"; tag: string; result: PullResult };

export interface PrepareResult {
  base_model: string;
  derived_model: string;
  num_ctx: number;
  recorded_in?: string;
  message: string;
}

/** What `model_use` saves in `[agent]`. */
export interface ModelChoice {
  provider: "claude" | "local";
  model?: string;
  endpoint?: string;
  allow_remote?: boolean;
}

// ---- guide (indie_agent::guide::Chunk) ----

export interface GuideSource {
  text: string;
  /** The docs page path, or `project`. */
  source: string;
  heading: string;
  /** The citation target: `reference/cli.md#indie-sim` or `project#latest-runs`. */
  url_or_path: string;
  score: number;
}

// ---- autopilot (indie_core::autopilot::events) ----

export type Step = "lint" | "sim" | "formal" | "synth" | "flow" | "signoff";
export const STEPS: Step[] = ["lint", "sim", "formal", "synth", "flow", "signoff"];
export type Purpose = "write" | "repair";
export type Decision = "approve" | "reject" | "pending";
export type PdkKind = "fab" | "learning";
export type Outcome = "succeeded" | "failed" | "budget_exhausted" | "waiting_for_approval" | "rejected" | "cancelled";
export type StopReason =
  | "step_failed"
  | "repair_limit"
  | "no_proposal"
  | "max_steps"
  | "max_model_time"
  | "max_tokens"
  | "waiting_for_approval"
  | "rejected"
  | "cancelled"
  | "model_error"
  | "step_error"
  | "apply_failed"
  | "setup";

export interface Budget {
  max_steps: number;
  max_repairs: number;
  max_model_secs: number;
  max_tokens: number;
}

export interface ProposalFile {
  path: string;
  new_file: boolean;
  rationale: string;
  /** A unified diff. */
  diff: string;
}

export interface ProposalBatch {
  batch: number;
  purpose: Purpose;
  step: Step | null;
  files: ProposalFile[];
}

export interface RunNextStep {
  command: string;
  note: string;
}

/** What the model does during one call, live (the Monitor tab). */
export type ModelActivity =
  | { kind: "text"; text: string }
  | { kind: "tool_call"; id: string; name: string; input: unknown }
  | { kind: "tool_result"; id: string; name: string; output: string; is_error: boolean };

export type AutopilotEvent =
  | { type: "started"; run_id: string; prompt: string | null; provider: string; model: string; approve_all: boolean; pdk: string | null; pdk_kind: PdkKind | null; steps: Step[]; budget: Budget }
  | { type: "step_started"; step: Step; attempt: number }
  | { type: "step_finished"; step: Step; ok: boolean; skipped: boolean; summary: string; run_dir: string | null; duration_ms: number }
  | { type: "model_request"; purpose: Purpose; step: Step | null; attempt: number }
  | { type: "model_activity"; activity: ModelActivity }
  | { type: "model_response"; input_tokens: number; output_tokens: number; files: number; rejected: string[]; note: string; duration_ms: number }
  | ({ type: "proposal_batch" } & ProposalBatch)
  | { type: "approval"; batch: number; decision: Decision; automatic: boolean }
  | { type: "repair_attempt"; step: Step; n: number; of: number }
  | { type: "stopped"; reason: StopReason; step: Step | null; message: string }
  | { type: "finished"; outcome: Outcome; report: string; report_paths: string[]; next_step: RunNextStep | null }
  /** Added by the app backend when a run could not even start. */
  | { type: "error"; message: string };

export interface AutopilotPayload {
  run: number;
  /** Epoch milliseconds, taken in Rust when the event was forwarded. */
  ts_ms: number;
  event: AutopilotEvent;
}

/** What the panel asks `autopilot_start` for. */
export interface AutopilotArgs {
  prompt?: string;
  rtl?: string[];
  tb?: string[];
  repair?: boolean;
  until?: Step;
  formal?: boolean;
  approve_all?: boolean;
  /** The active chat tab's own model; left out, the run uses the default model. */
  choice?: ModelChoice;
}
