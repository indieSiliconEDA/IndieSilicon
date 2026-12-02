import type { Phase } from "./types.ts";

/** The word for a phase, shown beside its icon. */
export const PHASE_WORD: Record<Phase, string> = {
  idle: "not run",
  queued: "waiting",
  running: "running",
  pass: "passed",
  fail: "failed",
  error: "error",
  skip: "skipped",
};

export const phaseWord = (phase: Phase): string => PHASE_WORD[phase];
