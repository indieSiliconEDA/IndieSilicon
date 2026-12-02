// Types of the layout cross-probe feature. They mirror `app/src-tauri/src/layout.rs` and
// `crates/indie-layout/src/probe.rs`.

/** `[left, bottom, right, top]` in microns. */
export type Rect = [number, number, number, number];

export interface OpenPayload {
  /** True when the KLayout that was already running switched layouts (no new process). */
  reused: boolean;
  top_cell: string;
  run_dir: string;
  lyp: string | null;
  /** Why there is no layer properties file, when there is none. */
  lyp_note: string | null;
  /** The run has a KLayout marker database (otherwise DRC clicks highlight the box only). */
  has_markers: boolean;
}

export interface Shown {
  by: "marker" | "box";
  area: Rect;
  viewport: Rect;
  /** Why the box fallback was used. */
  note: string | null;
}

export interface NamedBox {
  instance: string;
  master: string;
  bbox: Rect;
}

export interface PathShown {
  shown: Shown;
  boxes: NamedBox[];
  /** Pins that are not placed cells (ports, or names the database does not know). */
  missing: string[];
}

/** A selection made in KLayout. */
export interface Picked {
  count: number;
  cell: string | null;
  layer: string | null;
  layer_name: string | null;
  area: Rect | null;
  instance: string | null;
  master: string | null;
  /** `file:line.col` from the netlist, usually absent. */
  source: string | null;
}

export interface Polled {
  selections: Picked[];
  closed: boolean;
}

export interface LayoutStatus {
  open: boolean;
  run_dir: string | null;
  gds: string | null;
  has_lyp: boolean;
  has_instances: boolean;
}
