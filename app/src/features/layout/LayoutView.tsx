import { useEffect, useState } from "react";

import { Button, EmptyState, KeyValueList, StatusPill, icons } from "../../ui/index.ts";
import type { Status } from "../../ui/index.ts";
import { flowBridge } from "../flow/bridge.ts";
import { openFlow } from "../flow/api.ts";
import type { RunEntry, RunStatus } from "../flow/types.ts";
import { getProjectRoot } from "../project/api.ts";
import { cancelLayout, closeLayout, openRun, openSelectionSource, runThumbnail, useLayout } from "./api.ts";

import "../viewer-chrome.css";
import "./layout.css";

const RUN_PILL: Record<RunStatus, Status> = { ok: "ok", failed: "error", cancelled: "neutral", incomplete: "warn", corrupt: "error" };

function Thumbnail({ runDir }: { runDir: string }) {
  const [state, setState] = useState<{ url: string } | { error: string } | null>(null);
  useEffect(() => {
    let live = true;
    runThumbnail(runDir).then(
      (url) => live && setState({ url }),
      (e: unknown) => live && setState({ error: e instanceof Error ? e.message : String(e) }),
    );
    return () => {
      live = false;
    };
  }, [runDir]);
  if (!state)
    return (
      <div className="lay-thumb lay-thumb--empty">
        <icons.LoaderCircle size={16} className="vw-spin" aria-hidden="true" />
        Rendering...
      </div>
    );
  if ("error" in state)
    return (
      <div className="lay-thumb lay-thumb--empty" title={state.error}>
        <icons.ImageOff size={16} aria-hidden="true" />
        No picture
      </div>
    );
  return <img className="lay-thumb" src={state.url} alt={`Layout of ${runDir}`} />;
}

function RunCard({ run, active, busy }: { run: RunEntry; active: boolean; busy: boolean }) {
  return (
    <li className={`ui-card lay-run${active ? " lay-run--active" : ""}`}>
      <Thumbnail runDir={run.dir} />
      <div className="lay-run__meta">
        <div className="lay-run__head">
          <b>{run.name}</b>
          <StatusPill status={RUN_PILL[run.status]}>{run.status}</StatusPill>
        </div>
        <div className="vw-dim">{run.summary}</div>
        <button
          type="button"
          className={`ui-btn ${active ? "ui-btn--ghost" : "ui-btn--secondary"}`}
          disabled={busy}
          onClick={() => void openRun(run.dir)}
          aria-label={`Open ${run.name} in KLayout`}
        >
          <icons.ExternalLink size={14} aria-hidden="true" />
          {active ? "Shown in KLayout" : "Open in KLayout"}
        </button>
      </div>
    </li>
  );
}

export function LayoutView() {
  const { open, busy, runDir, lypNote, last, error, selection } = useLayout((s) => s);
  const [runs, setRuns] = useState<RunEntry[] | null>(null);
  const [runsError, setRunsError] = useState<string | null>(null);
  // "Try again" after the run list could not be read.
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    const root = getProjectRoot();
    if (!root) return;
    flowBridge.runs(root).then(
      (all) => {
        setRunsError(null);
        setRuns(all.filter((r) => r.op === "flow"));
      },
      (e: unknown) => setRunsError(e instanceof Error ? e.message : String(e)),
    );
  }, [open, attempt]);

  return (
    <div className="lay vw ui-scope">
      <div className="vw-bar" role="toolbar" aria-label="Layout">
        <icons.Cpu size={16} aria-hidden="true" />
        <h2 className="vw-bar__title lay-title">Layout</h2>
        <StatusPill status={open ? "ok" : "neutral"}>{open ? "KLayout open" : "KLayout closed"}</StatusPill>
        <span className="vw-spacer" />
        {busy && (
          <Button onClick={() => void cancelLayout()}>
            <icons.Square size={14} aria-hidden="true" />
            Cancel
          </Button>
        )}
        {open && (
          <Button onClick={() => void closeLayout()}>
            <icons.X size={14} aria-hidden="true" />
            Close KLayout
          </Button>
        )}
        <Button variant="primary" disabled={busy} onClick={() => void openRun(null)}>
          {busy ? <icons.LoaderCircle size={14} className="vw-spin" aria-hidden="true" /> : <icons.ExternalLink size={14} aria-hidden="true" />}
          {busy ? "Starting KLayout..." : open ? "Show the latest run" : "Open the latest run in KLayout"}
        </Button>
      </div>
      <p role="status" className="vw-notice">
        <icons.Info size={14} aria-hidden="true" />
        <span>
          {open ? `KLayout is open${runDir ? ` on ${runDir}` : ""}.` : "KLayout is not running."} {last}
        </span>
      </p>
      {error && (
        <div className="vw-notice vw-notice--error" role="alert">
          <icons.CircleAlert size={14} aria-hidden="true" />
          {error}
        </div>
      )}

      <div className="lay-body">
        {lypNote && <p className="vw-dim">{lypNote}.</p>}

        <section className="ui-card lay-card" aria-label="Selection in KLayout">
          <header className="ui-card__head">
            <h3 className="ui-card__title">Selected in KLayout</h3>
          </header>
          <div className="ui-card__body">
            {selection ? (
              <KeyValueList
                items={[
                  { label: "Cell", value: <span className="vw-mono">{selection.instance ?? selection.cell ?? "-"}</span> },
                  ...(selection.master ? [{ label: "Type", value: <span className="vw-mono">{selection.master}</span> }] : []),
                  { label: "Layer", value: <span className="vw-mono">{selection.layer_name ?? selection.layer ?? "-"}</span> },
                  {
                    label: "Source",
                    value: selection.source ? (
                      <button type="button" className="vw-link" onClick={() => void openSelectionSource(selection)}>
                        {selection.source}
                      </button>
                    ) : (
                      <span className="vw-dim">none: the flow drops source locations when it maps the design to library cells</span>
                    ),
                  },
                ]}
              />
            ) : (
              <EmptyState icon={<icons.Waypoints size={24} />} title="Nothing selected" hint="Select a shape in KLayout (the instance is found only after a timing path was shown)." />
            )}
          </div>
        </section>

        <section aria-label="Flow runs">
          <h3 className="lay-h">Flow runs</h3>
          {runsError && (
            <div className="vw-notice vw-notice--error" role="alert">
              <icons.CircleAlert size={14} aria-hidden="true" />
              <span>{runsError}</span>
              <span className="vw-spacer" />
              <Button onClick={() => setAttempt((n) => n + 1)}>Try again</Button>
            </div>
          )}
          {runs === null && !runsError && (
            <div className="vw-dim lay-loading">
              <icons.LoaderCircle size={14} className="vw-spin" aria-hidden="true" />
              Reading the flow runs...
            </div>
          )}
          {runs?.length === 0 && !runsError && (
            <EmptyState
              icon={<icons.Workflow size={24} />}
              title="No flow runs yet."
              hint="A finished flow run shows its layout here."
              action={
                <Button variant="primary" onClick={openFlow}>
                  Open the flow graph
                </Button>
              }
            />
          )}
          <ul className="lay-runs">
            {runs?.map((r) => (
              <RunCard key={r.dir} run={r} active={open && runDir === r.dir} busy={busy} />
            ))}
          </ul>
        </section>
      </div>
    </div>
  );
}
