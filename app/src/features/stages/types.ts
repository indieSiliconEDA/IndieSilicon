// The shape of `project_status` lives in ipc/types.ts (it mirrors crates/indie-core/src/status.rs and is
// checked against the Rust-written fixtures). Re-exported here so the stage code has one import.

export type { ProjectStatus, StageState, StageStatus } from "../../ipc/types.ts";
export type { StatusCheck as StageCheck } from "../../ipc/types.ts";
