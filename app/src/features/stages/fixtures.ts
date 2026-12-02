// Hand-written `project_status` answers for the tests (U1a's real output has this shape).

import { STAGES } from "../../core/stages.ts";
import type { ProjectStatus, StageState, StageStatus } from "./types.ts";

function stage(id: StageStatus["stage"], state: StageState, summary = ""): StageStatus {
  return { stage: id, state, summary, checks: summary ? [{ id: `${id}.check`, label: summary, state, run: "20261130-101500-lint", finished_at: "2026-11-30T10:15:00Z" }] : [] };
}

export const EMPTY_PROJECT: ProjectStatus = {
  stages: STAGES.map((s) => stage(s.id, "not_run")),
  pdk_class: null,
  learning_note: null,
};

/** Simulation passed, lint warns, the flow failed. */
export const MIXED_PROJECT: ProjectStatus = {
  stages: [
    stage("design", "ok", "No lint errors"),
    stage("verify", "warn", "Simulation passed, 2 lint warnings"),
    stage("synthesize", "ok", "Synthesis finished"),
    stage("implement", "fail", "Flow failed in routing"),
    stage("analyze", "not_run"),
  ],
  pdk_class: "fab",
  learning_note: null,
};

export const LEARNING_PROJECT: ProjectStatus = {
  stages: STAGES.map((s) => stage(s.id, "ok", `${s.label} checks passed`)),
  pdk_class: "learning",
  learning_note: "Learning PDK: results are for study only.",
};
