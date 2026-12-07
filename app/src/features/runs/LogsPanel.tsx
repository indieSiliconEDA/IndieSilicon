// The dock's Logs tab: the log of the selected run (default: the latest), streaming while it runs.
// It replaces the old Output panel: the streamed output of this session's runs still comes from the
// runs store, and the log of any other run is read from its `log.txt` through the core.

import { useEffect, useMemo, useRef, useState } from "react";

import { layoutStore } from "../../core/layout.ts";
import { useStore } from "../../core/store.ts";
import { dockApi } from "../../ipc/index.ts";
import { Button } from "../../ui/index.ts";
import { ArrowDownToLine, ChevronDown, ChevronUp, Copy, Search } from "../../ui/icons.ts";
import { useProjectRoot } from "../project/api.ts";
import { openSchematic } from "../schematic/api.ts";
import { openWaveform, waveformActionFor } from "../waveform/api.ts";
import { clearOutput, useRuns } from "./api.ts";
import { LOG_BYTES, pickLogTarget, runIdOf, useDock, visibleRuns } from "./dock.ts";
import { findLines, splitLog } from "./format.ts";
import type { LogLine, LogViewHandle } from "./VirtualLog.tsx";
import { VirtualLog } from "./VirtualLog.tsx";
import "./dock.css";

/** A log read from disk, or the reason it could not be. Valid for the run whose `key` it carries. */
interface Disk {
  key: string;
  error?: string;
  lines: LogLine[];
  truncated: boolean;
  totalBytes: number;
}

const NO_LINES: LogLine[] = [];

const mb = (bytes: number) => `${(bytes / (1024 * 1024)).toFixed(1)} MB`;

export function LogsPanel() {
  const root = useProjectRoot();
  const current = useRuns((s) => s.current);
  const storeLines = useRuns((s) => s.lines);
  const dropped = useRuns((s) => s.dropped);
  const last = useRuns((s) => s.last);
  const dock = useDock((s) => s);
  const bottomHeight = useStore(layoutStore, (s) => s.bottomHeight);
  const running = current !== null;
  const runs = useMemo(() => visibleRuns(dock.runs, current).shown, [dock.runs, current]);

  const target = pickLogTarget({
    selected: dock.selected,
    runs,
    running,
    sessionRunId: runIdOf(last?.record),
    hasStoreLines: storeLines.length > 0,
    refreshing: dock.refreshing,
  });
  const diskRun = target.kind === "disk" ? target.run : null;
  const diskKey = diskRun && root ? `${root}|${diskRun.id}|${diskRun.status}|${diskRun.duration_ms}` : null;

  const runOp = diskRun?.op;
  const runName = diskRun?.name;
  const [disk, setDisk] = useState<Disk | null>(null);
  useEffect(() => {
    if (!diskKey || !root || !runOp || !runName) return;
    let live = true;
    dockApi
      .runLog(root, runOp, runName, LOG_BYTES)
      .then((log) => live && setDisk({ key: diskKey, lines: splitLog(log.text), truncated: log.truncated, totalBytes: log.total_bytes }))
      .catch((e: unknown) => live && setDisk({ key: diskKey, lines: NO_LINES, truncated: false, totalBytes: 0, error: e instanceof Error ? e.message : String(e) }));
    return () => {
      live = false;
    };
  }, [diskKey, root, runOp, runName]);

  // Until the log of this run has arrived there is nothing to show (`loading`).
  const fromDisk = diskKey !== null && disk?.key === diskKey ? disk : null;
  const loading = diskKey !== null && fromDisk === null;
  const lines: LogLine[] = target.kind === "store" ? storeLines : (fromDisk?.lines ?? NO_LINES);

  const [query, setQuery] = useState("");
  const [cur, setCur] = useState(-1);
  const [follow, setFollow] = useState(true);
  const view = useRef<LogViewHandle | null>(null);
  const matches = useMemo(() => findLines(lines, query), [lines, query]);

  // Another run: start at its end again.
  const sourceKey = target.kind === "disk" ? target.run.id : target.kind;
  const [seenSource, setSeenSource] = useState(sourceKey);
  if (seenSource !== sourceKey) {
    setSeenSource(sourceKey);
    setFollow(true);
  }

  const go = (next: number) => {
    if (matches.length === 0) return;
    const i = (next + matches.length) % matches.length;
    setCur(i);
    setFollow(false);
    view.current?.reveal(matches[i]!);
  };
  // A new search starts at its first match.
  const search = (value: string) => {
    const found = findLines(lines, value);
    setQuery(value);
    setCur(found.length > 0 ? 0 : -1);
    if (found.length > 0) {
      setFollow(false);
      view.current?.reveal(found[0]!);
    }
  };

  const [copied, setCopied] = useState(false);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(lines.map((l) => l.text).join("\n"));
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      /* no clipboard permission: nothing to report beyond the missing "Copied" */
    }
  };

  const latest = dock.selected === null;
  const lastRecord = last?.record;
  const waveAction = latest && !running ? waveformActionFor(lastRecord) : null;
  const showSchematic = latest && !running && lastRecord?.op === "synth" && lastRecord.ok;
  const title =
    target.kind === "disk"
      ? `${target.run.op} #${target.run.number}, ${target.run.name}`
      : target.kind === "missing"
        ? "Run not found"
        : running
          ? `${current.op} ${current.cancelling ? "cancelling" : "running"} (live)`
          : last?.record
            ? `Latest run: ${last.record.op}`
            : "Output of the latest run";

  const count = !query ? "" : matches.length === 0 ? "No matches" : `${cur + 1} of ${matches.length}`;
  const empty =
    target.kind === "missing"
      ? "This run is no longer in the list. Pick one in the Runs tab."
      : loading
        ? "Loading the log..."
        : fromDisk?.error
          ? `Could not read the log: ${fromDisk.error}`
          : lines.length === 0
            ? "Run Lint, Sim or Synth to see output here."
            : null;

  return (
    <div className="logs">
      <div className="logs__bar" role="toolbar" aria-label="Log tools">
        <span className="logs__title" title={title}>
          {title}
        </span>
        <div className="logs__find">
          <Search size={13} aria-hidden="true" />
          <input
            type="search"
            className="logs__input"
            aria-label="Find in log"
            placeholder="Find in log"
            value={query}
            onChange={(e) => search(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                go(cur + (e.shiftKey ? -1 : 1));
              }
            }}
          />
          <span className="logs__count" aria-live="polite">
            {count}
          </span>
          <Button variant="icon" label="Previous match" disabled={matches.length === 0} onClick={() => go(cur - 1)}>
            <ChevronUp size={14} aria-hidden="true" />
          </Button>
          <Button variant="icon" label="Next match" disabled={matches.length === 0} onClick={() => go(cur + 1)}>
            <ChevronDown size={14} aria-hidden="true" />
          </Button>
        </div>
        <span className="logs__spacer" />
        {waveAction && (
          <Button variant="primary" onClick={() => openWaveform(waveAction.path)}>
            {waveAction.label}
          </Button>
        )}
        {latest && !running && !waveAction && lastRecord?.op === "sim" && (
          <span className="logs__hint" title="Add $dumpfile(&quot;waves.vcd&quot;); $dumpvars(0, <testbench>); to the testbench's initial block">
            No waveform: the testbench has no $dumpfile
          </span>
        )}
        {showSchematic && (
          <button type="button" className="link-btn" onClick={() => void openSchematic({ refresh: true })}>
            Schematic
          </button>
        )}
        <Button variant="ghost" aria-pressed={follow} onClick={() => setFollow((f) => !f)} title="Keep the view at the end of the log">
          <ArrowDownToLine size={14} aria-hidden="true" />
          Follow output
        </Button>
        <Button variant="ghost" onClick={() => void copy()} disabled={lines.length === 0}>
          <Copy size={14} aria-hidden="true" />
          {copied ? "Copied" : "Copy"}
        </Button>
        {target.kind === "store" && (
          <button type="button" className="link-btn" onClick={clearOutput} disabled={running || storeLines.length === 0}>
            Clear
          </button>
        )}
      </div>
      {target.kind === "store" && dropped > 0 && <div className="logs__note">{dropped} earlier lines are hidden here; the whole log is in the run folder.</div>}
      {fromDisk?.truncated && (
        <div className="logs__note">
          Showing the end of the log ({mb(LOG_BYTES)} of {mb(fromDisk.totalBytes)}). The whole file is runs/{diskRun?.op}/{diskRun?.name}/log.txt.
        </div>
      )}
      {empty ? (
        <div className="empty-hint">{empty}</div>
      ) : (
        <VirtualLog
          lines={lines}
          query={query}
          matches={matches}
          current={matches.length > 0 ? cur : -1}
          follow={follow}
          onFollowChange={setFollow}
          fallbackHeight={Math.max(60, bottomHeight - 80)}
          handle={view}
        />
      )}
    </div>
  );
}
