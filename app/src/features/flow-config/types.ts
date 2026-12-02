// What `app/src-tauri/src/flow_config.rs` sends (the shapes of `indie_flow::variables`).

export type VarType =
  | "bool"
  | "int"
  | "number"
  | "string"
  | "path"
  | "any"
  | { enum: string[] }
  | { list: VarType }
  | { tuple: VarType[] }
  | { dict: VarType[] }
  | { optional: VarType }
  | { union: VarType[] }
  | { object: Record<string, VarType> };

export interface VarSpec {
  name: string;
  type: VarType;
  default: unknown;
  description: string;
  units: string | null;
  deprecated_names: string[];
  stage: string;
  /** indie writes it from `[project]`, `[constraints]` or `[pdk]`: not editable here. */
  managed: boolean;
  /** The step a change reruns from. */
  first_step: string;
}

export interface ConfigInfo {
  engine: "librelane" | "orfs";
  pdk: string | null;
  /** False for the curated ORFS list. */
  verified: boolean;
  note: string | null;
  /** Step ids in flow order. */
  steps: string[];
  variables: VarSpec[];
}

export interface Issue {
  name: string;
  level: "error" | "warning";
  message: string;
}

export interface Invalidation {
  from: string;
  rerun: number;
  total: number;
  caused_by: string;
}

export interface ConfigView {
  text: string;
  config: Record<string, unknown>;
  issues: Issue[];
  invalidation: Invalidation | null;
}
