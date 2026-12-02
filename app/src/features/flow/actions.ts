// What "Run to here", "Rerun from here" and "Skip" may do for one step. The graph's context menu
// and the Tasks panel both ask this, so the two cannot drift. Pure; the commands are in api.ts.

import type { StepInfo } from "./types.ts";

export interface StepAction {
  disabled: boolean;
  /** Why it is disabled (shown as a title / description), or undefined. */
  reason?: string;
}

export interface StepActions {
  runTo: StepAction;
  rerunFrom: StepAction;
  skip: StepAction;
}

export function stepActions(step: StepInfo, steps: StepInfo[], opts: { running: boolean; hasHistory: boolean }): StepActions {
  const first = steps[0]?.id === step.id;
  const busy = opts.running ? "A flow run is in progress" : undefined;
  const noHistory = !first && !opts.hasHistory ? "Run the whole flow once first: the earlier steps are taken from that run" : undefined;
  return {
    runTo: { disabled: opts.running, reason: busy },
    rerunFrom: { disabled: opts.running || !!noHistory, reason: busy ?? noHistory },
    skip: { disabled: !step.optional, reason: step.optional ? undefined : "Only optional steps can be skipped" },
  };
}
