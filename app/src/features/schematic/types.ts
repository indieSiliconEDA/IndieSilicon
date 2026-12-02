// TypeScript mirror of `crates/indie-core/src/schematic.rs`. The shapes are checked against
// real output by `fixtures/*.index.json` (written by a Rust test) and `parse.ts`.

import type { RunRecord } from "../../ipc/index.ts";

/** A source range, 1-based. `file` is project-relative as Yosys wrote it, or absolute. */
export interface SrcRef {
  file: string;
  line: number;
  column: number;
  end_line: number;
  end_column: number;
}

export interface CellInfo {
  name: string;
  /** Yosys cell type (`$add`, `$mux`, ...) or, for an instance, the module's name. */
  type: string;
  /** Set when the cell is an instance of another module of the design. */
  instance_of: string | null;
  src: SrcRef[];
}

export interface PortInfo {
  name: string;
  direction: string;
  width: number;
  src: SrcRef[];
}

export interface NetInfo {
  name: string;
  /** Yosys bit ids, constants left out. */
  bits: number[];
  src: SrcRef[];
}

export interface ModuleInfo {
  name: string;
  is_top: boolean;
  blackbox: boolean;
  src: SrcRef[];
  cells: CellInfo[];
  ports: PortInfo[];
  nets: NetInfo[];
}

export interface SchematicIndex {
  top: string | null;
  modules: ModuleInfo[];
}

/** The raw `write_json` output; netlistsvg reads it as is. */
export interface YosysNetlist {
  creator?: string;
  modules: Record<string, YosysModule>;
}

export interface YosysModule {
  attributes?: Record<string, unknown>;
  ports?: Record<string, unknown>;
  cells?: Record<string, YosysCell>;
  netnames?: Record<string, unknown>;
  [key: string]: unknown;
}

export interface YosysCell {
  type: string;
  [key: string]: unknown;
}

export interface SchematicData {
  index: SchematicIndex;
  netlist: YosysNetlist;
}

/** What `schematic_generate` returns: the run, and its data when the run produced any. */
export interface Generated {
  record: RunRecord;
  data: SchematicData | null;
}
