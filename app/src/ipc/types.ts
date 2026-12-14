// TypeScript mirror of the Rust types the app exchanges with `indie-core`.
//
// Source of truth (keep in sync, the fixture tests catch drift):
//   Diagnostic, Severity       crates/indie-tools/src/diag.rs
//   Event, RunRecord, ...      crates/indie-core/src/run.rs
//   DoctorReport, ...          crates/indie-core/src/doctor.rs
//   ProjectInfo, Run*Payload   app/src-tauri/src/commands.rs
//   ProjectStatus              crates/indie-core/src/status.rs
//   ProjectSummary             crates/indie-core/src/summary.rs
//   RecentProject              app/src-tauri/src/home.rs
//   DockRun, RunLog            app/src-tauri/src/runs_dock.rs
//   TreeNode                   app/src-tauri/src/files.rs
//
// Optional Rust fields use `skip_serializing_if`, so they are *absent* in JSON, not null.

export type Severity = "note" | "warning" | "error";

export interface Diagnostic {
  severity: Severity;
  tool: string;
  /** Absolute host path. */
  file?: string;
  /** 1-based. */
  line?: number;
  /** 1-based. */
  column?: number;
  code?: string;
  message: string;
}

export type Stream = "stdout" | "stderr";

/** Streamed while an operation runs (`indie_core::Event`, tagged by `event`). */
export type CoreEvent =
  | { event: "run_started"; op: string; run_dir: string }
  | { event: "command"; tool: string; backend: string; argv: string[] }
  | { event: "line"; stream: Stream; text: string };

export interface CommandRecord {
  tool: string;
  backend: string;
  argv: string[];
  exit_code: number | null;
  duration_ms: number;
  timed_out: boolean;
  cancelled: boolean;
}

export interface RunRecord {
  op: string;
  ok: boolean;
  summary: string;
  run_dir: string;
  /** RFC 3339 timestamp. */
  started: string;
  duration_ms: number;
  commands: CommandRecord[];
  diagnostics: Diagnostic[];
  /** Operation specific, free-form. */
  metrics: Record<string, unknown>;
  artifacts: string[];
}

export interface BackendStatus {
  label: string;
  available: boolean;
}

export type ToolStage =
  | "lint"
  | "simulation"
  | "formal"
  | "synthesis"
  | "physical"
  | "signoff"
  | "language"
  | "debug"
  | "infra";

export interface ToolStatus {
  name: string;
  purpose: string;
  stage: ToolStage;
  phase: number;
  found: boolean;
  backend?: string;
  program?: string;
  version?: string;
}

export interface DoctorReport {
  backends: BackendStatus[];
  tools: ToolStatus[];
}

export interface ProjectInfo {
  name: string;
  /** Absolute project root. */
  root: string;
  top: string;
  backends: BackendStatus[];
  /** `[sim]` is set up; absent from old fixtures: true. */
  has_sim?: boolean;
  /** `[test]` (cocotb) is set up. */
  has_tests?: boolean;
  /** The testbench top module (`[sim] top`). */
  sim_top?: string | null;
  /** Set when the project is stored inside a WSL distro (the engine): the distro and the Linux path of the project. */
  engine?: { distro: string; path: string } | null;
}

/** A top module named in indie.toml that no source file declares (`missing_tops`). */
export interface MissingTop {
  role: "design" | "testbench";
  /** The name in indie.toml. */
  name: string;
  /** Modules the files for this role do declare; `path` is relative to the root. */
  found: { module: string; path: string }[];
}

export type StageId = "design" | "verify" | "synthesize" | "implement" | "analyze";
export type StageState = "not_run" | "ok" | "warn" | "fail";

export interface StatusCheck {
  id: string;
  label: string;
  state: StageState;
  /** `<op>/<timestamp>` of the run behind this check; null when it never ran. */
  run: string | null;
  /** RFC 3339; null when it never ran. */
  finished_at: string | null;
}

export interface StageStatus {
  stage: StageId;
  state: StageState;
  summary: string;
  checks: StatusCheck[];
}

/** crates/indie-core/src/status.rs (`indie status --json`). Always five stages, in order. */
export interface ProjectStatus {
  stages: StageStatus[];
  pdk_class: "fab" | "learning" | null;
  /** The Learning-PDK banner; shown on Implement and Analyze. */
  learning_note: string | null;
}

/** crates/indie-core/src/summary.rs (`indie info --json`). Every missing value is null. */
export interface ProjectSummary {
  name: string;
  pdk: string | null;
  pdk_class: "fab" | "learning" | null;
  learning_note: string | null;
  top: string;
  /** RFC 3339: newest change of `indie.toml` or an RTL source. */
  modified: string | null;
  /** `Verilog`, `SystemVerilog`, `VHDL`, or several joined by ", ". */
  language: string | null;
  constraints: { clock_port: string; clock_period_ns: number } | null;
  last_run: { op: string; ok: boolean; finished_at: string | null; summary: string } | null;
  synth: { run: string; cells: number | null; area_um2: number | null } | null;
  sta: { run: string; wns_ns: number | null; fmax_mhz: number | null } | null;
}

/** app/src-tauri/src/home.rs: one row of the recent-projects list. `summary` is null when the folder holds no readable indie.toml. */
export interface RecentProject {
  path: string;
  name: string;
  opened_at: string;
  summary: ProjectSummary | null;
  /** Set when the project is stored inside a WSL distro (the engine): the distro and the Linux path. */
  engine?: { distro: string; path: string } | null;
}

export type DockRunStatus = "ok" | "failed" | "cancelled" | "incomplete" | "corrupt";

/** app/src-tauri/src/runs_dock.rs: one row of the dock's Runs table (`indie runs --json` has the same fields). */
export interface DockRun {
  /** Position in the project's history, 1 = oldest. */
  number: number;
  /** `op/name`. */
  id: string;
  op: string;
  /** The run folder name (a timestamp): what `run_log` takes as its `id`. */
  name: string;
  status: DockRunStatus;
  duration_ms: number | null;
  /** RFC 3339. */
  started: string | null;
  summary: string;
  /** The project's top module. */
  design: string;
  errors: number;
  warnings: number;
}

/** app/src-tauri/src/runs_dock.rs: the end of a run's `log.txt`. `truncated`: older output was cut at a line boundary. */
export interface RunLog {
  text: string;
  truncated: boolean;
  total_bytes: number;
}

export interface TemplateInfo {
  name: string;
  description: string;
}

export interface TreeNode {
  name: string;
  /** Absolute host path. */
  path: string;
  kind: "file" | "dir";
  children?: TreeNode[];
}

/** Payload of the `indie:run-event` Tauri event. */
export interface RunEventPayload {
  run_id: string;
  event: CoreEvent;
}

/** Payload of the `indie:run-finished` Tauri event. Exactly one of record/error is set. */
export interface RunFinishedPayload {
  run_id: string;
  record?: RunRecord;
  error?: string;
}

export type OpName = "lint" | "sim" | "synth";
