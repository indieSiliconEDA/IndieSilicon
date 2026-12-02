// The dock's Runs tab: every run of the project, newest first, with a live row for the operation that is
// running now. The table is the kit's virtualised Table. A click or the arrow keys select a run (the Logs
// tab shows it), double-click or Enter opens its log.

import { useEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent, MouseEvent } from "react";

import { layoutStore } from "../../core/layout.ts";
import { useStore } from "../../core/store.ts";
import type { DockRun, DockRunStatus } from "../../ipc/index.ts";
import { Button, StatusPill, Table } from "../../ui/index.ts";
import type { Column, Status } from "../../ui/index.ts";
import { RefreshCw, Square } from "../../ui/icons.ts";
import { useProjectRoot } from "../project/api.ts";
import { cancelCurrent, useRuns } from "./api.ts";
import { LIVE, liveSince, openRun, pickLogTarget, refreshRuns, runIdOf, selectRun, useDock, visibleRuns } from "./dock.ts";
import { fmtDuration, fmtStart, taskLabel } from "./format.ts";
import "./dock.css";

const STATUS: Record<DockRunStatus, { status: Status; label: string }> = {
  ok: { status: "ok", label: "Passed" },
  failed: { status: "error", label: "Failed" },
  cancelled: { status: "warn", label: "Cancelled" },
  incomplete: { status: "warn", label: "Incomplete" },
  corrupt: { status: "error", label: "Corrupt" },
};

interface Row {
  id: string;
  number: number;
  task: string;
  design: string;
  status: Status;
  statusLabel: string;
  runtime: string;
  started: string;
  live: boolean;
  summary: string;
}

const fromRun = (r: DockRun): Row => ({
  id: r.id,
  number: r.number,
  task: taskLabel(r.op),
  design: r.design,
  status: STATUS[r.status].status,
  statusLabel: STATUS[r.status].label,
  runtime: r.duration_ms === null ? "-" : fmtDuration(r.duration_ms),
  started: fmtStart(r.started),
  live: false,
  summary: r.summary,
});

export function RunsPanel() {
  const root = useProjectRoot();
  const current = useRuns((s) => s.current);
  const last = useRuns((s) => s.last);
  const hasLines = useRuns((s) => s.lines.length > 0);
  const dock = useDock((s) => s);
  const bottomHeight = useStore(layoutStore, (s) => s.bottomHeight);
  const running = current !== null;

  // Elapsed time of the live row: counted here, from the moment this panel first saw the run.
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!running) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [running]);

  const { shown: runs, hidden } = useMemo(() => visibleRuns(dock.runs, current), [dock.runs, current]);
  const rows = useMemo<Row[]>(() => {
    const list = runs.map(fromRun);
    if (!current) return list;
    const at = liveSince(current.runId);
    const live: Row = {
      id: LIVE,
      number: hidden?.number ?? (dock.runs[0]?.number ?? 0) + 1,
      task: taskLabel(current.op),
      design: dock.runs[0]?.design ?? "",
      status: current.cancelling ? "warn" : "info",
      statusLabel: current.cancelling ? "Cancelling" : "Running",
      runtime: fmtDuration(Math.max(0, now - at)),
      started: fmtStart(new Date(at).toISOString()),
      live: true,
      summary: "",
    };
    return [live, ...list];
  }, [runs, hidden, current, now, dock.runs]);

  // The row the Logs tab shows right now (an explicit pick, or the latest run).
  const target = pickLogTarget({
    selected: dock.selected,
    runs,
    running,
    sessionRunId: runIdOf(last?.record),
    hasStoreLines: hasLines,
    refreshing: dock.refreshing,
  });
  const selectedId = target.kind === "disk" ? target.run.id : target.kind === "store" ? (running ? LIVE : (runIdOf(last?.record) ?? null)) : null;
  const selectedIndex = rows.findIndex((r) => r.id === selectedId);

  const picked = useRef<string | null>(null);
  const wrap = useRef<HTMLDivElement | null>(null);
  const select = (i: number) => {
    const row = rows[i];
    if (!row) return;
    picked.current = row.id;
    selectRun(row.id);
  };

  const columns: Column<Row>[] = [
    { header: "#", width: "52px", cell: (r) => r.number, align: "right" },
    { header: "Task", width: "130px", cell: (r) => <span title={r.summary || undefined}>{r.task}</span> },
    { header: "Design", width: "minmax(90px,1fr)", cell: (r) => r.design },
    {
      header: "Status",
      width: "210px",
      cell: (r) => (
        <span className="runs__status">
          <StatusPill status={r.status}>{r.statusLabel}</StatusPill>
          {r.live && !current?.cancelling && (
            <Button
              variant="secondary"
              className="runs__cancel"
              onClick={(e) => {
                e.stopPropagation();
                void cancelCurrent();
              }}
              // The table row handles Enter and Space itself; the button keeps them for its own click.
              onKeyDown={(e) => e.stopPropagation()}
            >
              <Square size={12} aria-hidden="true" />
              Cancel
            </Button>
          )}
        </span>
      ),
    },
    { header: "Runtime", width: "90px", cell: (r) => r.runtime, align: "right" },
    { header: "Started", width: "150px", cell: (r) => r.started },
  ];

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Enter" && picked.current && !(e.target as HTMLElement).closest("button")) {
      openRun(picked.current);
      return;
    }
    const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
    if (!step) return;
    const i = Math.min(rows.length - 1, Math.max(0, (selectedIndex < 0 ? (step > 0 ? -1 : rows.length) : selectedIndex) + step));
    e.preventDefault();
    select(i);
    // The row is rendered after the selection changes; move the focus to it.
    requestAnimationFrame(() => wrap.current?.querySelector<HTMLElement>(`[role="row"][aria-rowindex="${i + 2}"]`)?.focus());
  };
  const onDoubleClick = (e: MouseEvent<HTMLDivElement>) => {
    const t = e.target as HTMLElement;
    if (picked.current && t.closest('[role="row"]') && !t.closest("button")) openRun(picked.current);
  };

  return (
    <div className="runs">
      <div className="runs__bar">
        <span className="dim">{rows.length === 0 ? "No runs" : `${rows.length} run${rows.length === 1 ? "" : "s"}`}</span>
        <span className="dim">Select a run to see its log; double-click or press Enter to open it.</span>
        <span className="logs__spacer" />
        <Button variant="icon" label="Refresh the run list" disabled={!root || dock.refreshing} onClick={() => void refreshRuns()}>
          <RefreshCw size={14} aria-hidden="true" />
        </Button>
      </div>
      {dock.error && <div className="logs__note">Could not read the run list: {dock.error}</div>}
      {rows.length === 0 ? (
        <div className="empty-hint">{root ? "No runs yet. Run Lint, Sim or Synth, and every run of this project is listed here." : "Open a project to see its runs."}</div>
      ) : (
        <div className="runs__table" ref={wrap} onKeyDown={onKeyDown} onDoubleClick={onDoubleClick}>
          <Table label="Runs" rows={rows} columns={columns} height={Math.max(60, bottomHeight - 100)} selected={selectedIndex} onSelect={select} />
        </div>
      )}
    </div>
  );
}
