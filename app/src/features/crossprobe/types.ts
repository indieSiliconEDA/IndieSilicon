// Shapes of what `app/src-tauri/src/crossprobe.rs` sends (the serde form of
// `indie_core::hierarchy`). `parse.ts` validates them at the boundary.

export interface SrcRef {
  /** Project-relative, forward slashes. */
  file: string;
  line: number;
  column: number;
  end_line: number;
  end_column: number;
}

/** A signal of one instance. */
export interface SignalHit {
  /** Full hierarchical path, `tb.dut.u_mid.u_a.q`. */
  path: string;
  name: string;
  /** Path of the instance that holds it. */
  instance: string;
  module: string;
  kind: string;
  direction: string | null;
  type: string;
  decl: SrcRef;
}

export interface FindResult {
  hits: SignalHit[];
  /** False when the cursor's module did not declare the name and every module was searched. */
  scoped: boolean;
}

/** One place a signal is driven or read. */
export interface Link {
  at: SrcRef;
  /** `assign`, `blocking`, `nonblocking`, `initializer`, `condition` or `port`. */
  kind: string;
  scope?: string;
  /** For `port`: the signal on the other side of the module boundary. */
  via?: string;
  /** Other signals in the same statement (read by a driver, written by a load). */
  related: string[];
  /** The source line, trimmed. */
  text?: string;
}

export interface Connections {
  signal: SignalHit;
  drivers: Link[];
  loads: Link[];
}

export interface IndexStatus {
  available: boolean;
  /** A source changed after the index was built. */
  stale: boolean;
  /** The newest build failed (the design has errors); the index is the last good one. */
  newer_failure: string | null;
  run_dir: string | null;
  tops: string[];
  instances: number;
  signals: number;
}

/** The part of a run record the UI needs. */
export interface BuildRecord {
  ok: boolean;
  summary: string;
  diagnostics: { severity: string; message: string; file?: string; line?: number }[];
}

export interface Built {
  status: IndexStatus;
  record: BuildRecord | null;
}
