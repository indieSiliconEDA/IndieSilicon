// The log of one step (virtualised tail) and its files, in a dialog. It replaces the Flow tab's own
// step drawer: the Implement inspector shows the step's detail and opens this from "View log tail".

import { baseName, relativeTo } from "../../core/paths.ts";
import { Button, Dialog, StatusPill } from "../../ui/index.ts";
import type { Status } from "../../ui/index.ts";
import { openFile } from "../editor/api.ts";
import { getProjectRoot } from "../project/api.ts";
import { useFlow } from "./api.ts";
import { LogTail } from "./LogTail.tsx";
import "../viewer-chrome.css";
import "./flow.css";
import { STATE_LABEL, formatDuration } from "./model.ts";
import type { StepState } from "./types.ts";

/** Artifact kinds that are text files the editor can show. Layouts and databases are not. */
const TEXT_KINDS = new Set(["log", "metrics", "sdc", "netlist"]);
const isText = (kind: string) => TEXT_KINDS.has(kind) || kind.startsWith("report_");

const PILL: Record<StepState, Status> = { pending: "neutral", running: "info", ok: "ok", warn: "warn", fail: "error", skipped: "neutral" };

export function StepLogDialog({ stepId, onClose }: { stepId: string; onClose: () => void }) {
  const step = useFlow((s) => s.model.steps.find((x) => x.id === stepId));
  const node = useFlow((s) => s.model.nodes[stepId]);
  const runDir = useFlow((s) => s.model.runDir);
  if (!step || !node) return null;
  const root = getProjectRoot();
  const shown = (p: string) => (root ? relativeTo(root, p) : p);
  const logFile = node.artifacts.find((a) => a.kind === "log");
  const fallbackLog = runDir ? `${runDir.replace(/[\/]+$/, "")}/log.txt` : null;

  return (
    <Dialog
      open
      title={`Log: ${step.name}`}
      onClose={onClose}
      footer={
        <>
          {logFile ? (
            <Button onClick={() => void openFile(logFile.path)}>Open the step&apos;s log file</Button>
          ) : (
            fallbackLog && <Button onClick={() => void openFile(fallbackLog)}>Open the run&apos;s log.txt</Button>
          )}
          <Button variant="primary" onClick={onClose}>
            Close
          </Button>
        </>
      }
    >
      <div className="flow-logdlg">
        <div className="flow-logdlg__state">
          <StatusPill status={PILL[node.state]}>{STATE_LABEL[node.state]}</StatusPill>
          {node.durationMs !== null && <span className="vw-dim">{formatDuration(node.durationMs)}</span>}
          <span className="vw-dim vw-mono">{step.id}</span>
        </div>
        {node.logDropped > 0 && <div className="flow-log__note">{node.logDropped} earlier lines are only in the log file</div>}
        <LogTail lines={node.log} />
        {node.artifacts.length > 0 && (
          <section aria-label="Files">
            <h3 className="flow-logdlg__h">Files</h3>
            <ul className="flow-list">
              {node.artifacts.map((a, i) => (
                <li key={i}>
                  <span className="flow-tag">{a.kind}</span>{" "}
                  {isText(a.kind) ? (
                    <button type="button" className="vw-link" title={shown(a.path)} onClick={() => void openFile(a.path)}>
                      {baseName(a.path)}
                    </button>
                  ) : (
                    <span title={shown(a.path)}>{baseName(a.path)}</span>
                  )}
                </li>
              ))}
            </ul>
          </section>
        )}
      </div>
    </Dialog>
  );
}
