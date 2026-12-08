import { StatusButton } from "../panel/StatusButton.tsx";
import { cancelledOf, useRuns } from "./api.ts";
import { openRun, refreshRuns, runIdOf } from "./dock.ts";

// The Output panel became the dock's Logs tab (U4); the old name stays for importers.
export { LogsPanel as OutputPanel } from "./LogsPanel.tsx";

/** The last run, in words. The wrapper is a live region that stays mounted, so a start and a result are announced. */
export function RunStatus() {
  return (
    <span role="status">
      <RunStatusText />
    </span>
  );
}

function RunStatusText() {
  const current = useRuns((s) => s.current);
  const last = useRuns((s) => s.last);
  if (current) {
    return (
      <span className="warn">
        {current.op} {current.cancelling ? "cancelling..." : "running..."}
      </span>
    );
  }
  if (!last) return <span className="dim">No runs yet</span>;
  if (last.error) return <span className="bad">{last.op}: could not run</span>;
  const r = last.record!;
  const cancelled = cancelledOf(r);
  const id = runIdOf(r);
  return (
    <StatusButton tone={r.ok ? "ok" : cancelled ? "warn" : "error"} title={`Show the log of ${r.run_dir}`} disabled={!id} onClick={() => id && void refreshRuns().then(() => openRun(id))}>
      {r.op}: {r.summary} ({r.duration_ms} ms)
    </StatusButton>
  );
}
