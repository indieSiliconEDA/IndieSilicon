import { icons } from "../../ui/index.ts";
import { StatusButton } from "../panel/StatusButton.tsx";
import { explainRun, useAgent, useFailedRun } from "./api.ts";

/** Status bar button shown while the latest run is failing: asks the assistant why. */
export function ExplainStatus() {
  const failed = useFailedRun();
  const busy = useAgent((s) => s.busy);
  if (!failed) return null;
  return (
    <StatusButton tone="warn" icon={<icons.Bot size={12} aria-hidden="true" />} disabled={busy} title={`Ask the assistant why ${failed.op} failed`} onClick={() => void explainRun(failed)}>
      Explain {failed.op} failure
    </StatusButton>
  );
}
