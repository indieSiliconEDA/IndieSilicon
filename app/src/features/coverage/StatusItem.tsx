import { icons } from "../../ui/index.ts";
import { StatusButton } from "../panel/StatusButton.tsx";
import { formatPct, toggleCoverage, useCoverage } from "./api.ts";

/** Status bar: `coverage 88.9%` while shown, `coverage off` when a report exists but is hidden. */
export function CoverageStatus() {
  const { report, shown } = useCoverage((s) => ({ report: s.report, shown: s.shown }));
  if (!report) return null;
  const Icon = shown ? icons.ShieldCheck : icons.CircleSlash;
  return (
    <StatusButton tone={shown ? "ok" : "muted"} icon={<Icon size={12} aria-hidden="true" />} title={shown ? "Hide coverage marks" : "Show coverage marks"} onClick={() => void toggleCoverage()}>
      {shown ? `coverage ${formatPct(report.total_pct)}` : "coverage off"}
    </StatusButton>
  );
}
