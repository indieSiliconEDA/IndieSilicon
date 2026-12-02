// Toolbar-button status hooks for the run operations (kept out of RunsUi.tsx so that file
// only exports components, which React fast refresh needs).
import type { ActionStatus } from "../../core/registry.ts";
import type { OpName } from "../../ipc/index.ts";
import { useProjectRoot } from "../project/api.ts";
import { useRuns } from "./api.ts";

/** Returns the `useStatus` hook of the toolbar button for `op`. */
export function opStatus(op: OpName) {
  return function useOpStatus(): ActionStatus {
    const root = useProjectRoot();
    const current = useRuns((s) => s.current);
    return { enabled: root !== null && current === null, active: current?.op === op };
  };
}

export function useCancelStatus(): ActionStatus {
  const current = useRuns((s) => s.current);
  return { enabled: current !== null && !current.cancelling, hidden: current === null };
}
