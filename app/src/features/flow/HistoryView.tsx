// The sidebar: flow run history (from `RunIndex`, see 6E) and the metric diff of two picked runs.

import { useEffect } from "react";

import { Button, EmptyState, StatusPill, icons } from "../../ui/index.ts";
import type { Status } from "../../ui/index.ts";
import { openFlow, pickRun, refreshHistory, runRef, useFlow } from "./api.ts";
import { formatDuration, formatNumber, metricLabel } from "./model.ts";
import type { Judgement, MetricDelta, RunDiff, RunEntry, RunStatus } from "./types.ts";
import { useProjectRoot } from "../project/api.ts";

import "../viewer-chrome.css";
import "./flow.css";

const STATUS_PILL: Record<RunStatus, Status> = { ok: "ok", failed: "error", cancelled: "neutral", incomplete: "warn", corrupt: "error" };
const STATUS_LABEL: Record<RunStatus, string> = { ok: "ok", failed: "failed", cancelled: "cancelled", incomplete: "incomplete", corrupt: "corrupt" };

/** Words and a symbol as well as a colour: the verdict must not depend on telling red from green. */
const VERDICT: Record<Judgement, { text: string; mark: string }> = {
  improved: { text: "better", mark: "▲" },
  regressed: { text: "worse", mark: "▼" },
  unchanged: { text: "same", mark: "=" },
  changed: { text: "changed", mark: "◆" },
  added: { text: "new", mark: "+" },
  removed: { text: "gone", mark: "-" },
};

function show(v: unknown): string {
  if (typeof v === "number") return formatNumber(v);
  if (v === null || v === undefined) return "";
  return String(v);
}

function RunRow({ run, picked, onPick }: { run: RunEntry; picked: boolean; onPick: () => void }) {
  const id = runRef(run);
  return (
    <li className={`flow-run flow-run--${run.status}`}>
      <label>
        <input type="checkbox" checked={picked} onChange={onPick} aria-label={`Compare ${id}`} />
        <span className="flow-run__name">{run.name}</span>
        <StatusPill status={STATUS_PILL[run.status]}>{STATUS_LABEL[run.status]}</StatusPill>
      </label>
      <div className="flow-run__sub" title={run.problem ?? run.summary}>
        {run.summary || run.problem}
        {run.duration_ms !== null && ` (${formatDuration(run.duration_ms)})`}
      </div>
    </li>
  );
}

export function DiffTable({ diff }: { diff: RunDiff }) {
  const rows = diff.metrics.filter((m: MetricDelta) => m.judgement !== "unchanged");
  const counts = (j: Judgement) => diff.metrics.filter((m) => m.judgement === j).length;
  return (
    <div className="flow-diff" aria-label="Comparison of the two runs">
      <div className="flow-diff__head">
        <span>{diff.a.id}</span> to <span>{diff.b.id}</span>
      </div>
      {diff.status_changed && (
        <div className="flow-diff__status">
          status: {STATUS_LABEL[diff.a.status]} to {STATUS_LABEL[diff.b.status]}
        </div>
      )}
      {rows.length === 0 ? (
        <div className="vw-dim">No metric changed.</div>
      ) : (
        <table className="flow-table">
          <thead>
            <tr>
              <th scope="col">Metric</th>
              <th scope="col">A</th>
              <th scope="col">B</th>
              <th scope="col">Change</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((m) => (
              <tr key={m.key} className={`flow-verdict flow-verdict--${m.judgement}`}>
                <th scope="row">{m.key === "duration_ms" ? "Duration" : metricLabel(m.key)}</th>
                <td>{m.key === "duration_ms" ? formatDuration(m.a as number) : show(m.a)}</td>
                <td>{m.key === "duration_ms" ? formatDuration(m.b as number) : show(m.b)}</td>
                <td>
                  {m.delta !== null && `${m.delta > 0 ? "+" : ""}${formatNumber(m.delta)}${m.pct !== null ? ` (${m.pct > 0 ? "+" : ""}${m.pct.toFixed(1)}%)` : ""} `}
                  <span className="flow-verdict__word">
                    {VERDICT[m.judgement].mark} {VERDICT[m.judgement].text}
                  </span>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      <div className="vw-dim">
        {counts("improved")} better, {counts("regressed")} worse
      </div>
    </div>
  );
}

export function HistoryView() {
  const root = useProjectRoot();
  const history = useFlow((s) => s.history);
  const error = useFlow((s) => s.historyError);
  const picked = useFlow((s) => s.picked);
  const diff = useFlow((s) => s.diff);
  const diffError = useFlow((s) => s.diffError);

  useEffect(() => {
    if (root) void refreshHistory();
  }, [root]);

  if (!root) {
    return (
      <div className="sidebar-body flow-history ui-scope">
        <EmptyState icon={<icons.Workflow size={24} />} title="No project is open" hint="Open a project to see its flow runs." />
      </div>
    );
  }

  const openGraph = (
    <Button variant={history.length === 0 ? "primary" : "secondary"} onClick={openFlow}>
      <icons.Workflow size={14} aria-hidden="true" />
      Open the flow graph
    </Button>
  );

  return (
    <div className="sidebar-body flow-history ui-scope">
      <div className="flow-history__head">
        <h3 className="flow-history__title">Flow runs</h3>
        <Button variant="icon" label="Refresh the run history" title="Read the run history again" onClick={() => void refreshHistory()}>
          <icons.RefreshCw size={14} aria-hidden="true" />
        </Button>
      </div>
      {history.length > 0 && <div className="flow-history__open">{openGraph}</div>}
      {error && (
        <div className="vw-notice vw-notice--error" role="alert">
          <icons.CircleAlert size={14} aria-hidden="true" />
          <span>{error}</span>
          <span className="vw-spacer" />
          <Button onClick={() => void refreshHistory()}>Try again</Button>
        </div>
      )}
      {history.length === 0 && !error && <EmptyState icon={<icons.Workflow size={24} />} title="No flow runs yet." hint="A run appears here when the flow finishes. Open the graph to start one." action={openGraph} />}
      {history.length > 0 && <div className="vw-dim flow-history__hint">Tick two runs to compare their metrics.</div>}
      <ul className="flow-runs">
        {history.map((r) => (
          <RunRow key={runRef(r)} run={r} picked={picked.includes(runRef(r))} onPick={() => void pickRun(runRef(r))} />
        ))}
      </ul>
      {diffError && (
        <div className="vw-notice vw-notice--error" role="alert">
          <icons.CircleAlert size={14} aria-hidden="true" />
          {diffError}
        </div>
      )}
      {diff && <DiffTable diff={diff} />}
    </div>
  );
}
