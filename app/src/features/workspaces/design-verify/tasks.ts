import type { Status } from "../../../ui/index.ts";
import type { StageState } from "../../stages/types.ts";

// The steps of the Verify stage, in the order of docs/ui-roadmap.md. `id` is the check id of `project_status`
// (crates/indie-core/src/status.rs). `command` is the app command that runs the step; a step with no command
// in the app is run from the CLI (`cli`) and shown disabled with that reason.

export interface VerifyTask {
  id: string;
  label: string;
  command?: string;
  cli: string;
}

export const VERIFY_TASKS: VerifyTask[] = [
  { id: "lint", label: "Lint", command: "run.lint", cli: "indie lint" },
  { id: "sim", label: "Simulate", command: "run.sim", cli: "indie sim" },
  { id: "test", label: "Tests", command: "tests.runAll", cli: "indie test" },
  { id: "formal", label: "Formal", cli: "indie formal" },
  { id: "equiv", label: "Equivalence", cli: "indie equiv" },
  { id: "gls", label: "Gate-level sim", cli: "indie gls" },
  { id: "coverage", label: "Coverage", command: "coverage.run", cli: "indie sim --coverage" },
];

// The state is an icon shape plus a word, as in the stage bar.
export const STATE: Record<StageState, { status: Status; text: string }> = {
  not_run: { status: "neutral", text: "Not run" },
  ok: { status: "ok", text: "Passing" },
  warn: { status: "warn", text: "Warnings" },
  fail: { status: "error", text: "Failing" },
};
