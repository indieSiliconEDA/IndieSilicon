// The Flow tab: toolbar, the PDK banner and the graph. A step's detail is in the Implement inspector
// (its log tail opens from there), so this tab has no drawer of its own.

import { useEffect, useState } from "react";

import { runCommand } from "../../core/registry.ts";
import { Button, EmptyState, StatusPill, icons } from "../../ui/index.ts";
import type { Status } from "../../ui/index.ts";
import { useProjectRoot } from "../project/api.ts";
import { cancelFlow, loadFlow, runFlow, useFlow } from "./api.ts";
import { GraphView } from "./GraphView.tsx";
import { OptimizationPanel } from "./OptimizationPanel.tsx";

import "../viewer-chrome.css";
import "./flow.css";

export function FlowTab() {
  const root = useProjectRoot();
  const info = useFlow((s) => s.info);
  const infoError = useFlow((s) => s.infoError);
  const error = useFlow((s) => s.error);
  const run = useFlow((s) => s.run);
  const model = useFlow((s) => s.model);
  const [showOptimization, setShowOptimization] = useState(false);

  useEffect(() => {
    void loadFlow();
  }, [root]);

  if (!root) {
    return (
      <div className="vw ui-scope">
        <div className="vw-state">
          <EmptyState
            icon={<icons.Workflow size={32} />}
            title="No project is open"
            hint="The flow takes your design from RTL to layout. Open a project to see its steps."
            action={
              <Button variant="primary" onClick={() => void runCommand("project.open")}>
                <icons.FolderOpen size={14} aria-hidden="true" />
                Open project
              </Button>
            }
          />
        </div>
      </div>
    );
  }

  const counts = model.steps.reduce<Record<string, number>>((acc, s) => {
    const st = model.nodes[s.id]?.state ?? "pending";
    acc[st] = (acc[st] ?? 0) + 1;
    return acc;
  }, {});
  const outcome = model.outcome;
  const status: { pill: Status; text: string } | null = run
    ? { pill: "info", text: `Running: ${(counts["ok"] ?? 0) + (counts["warn"] ?? 0)} of ${model.steps.length} steps done` }
    : outcome
      ? outcome.cancelled
        ? { pill: "neutral", text: "Cancelled" }
        : { pill: outcome.ok ? "ok" : "error", text: `${outcome.ok ? "Finished" : "Failed"}: ${outcome.summary}` }
      : null;
  const loading = !info && !infoError;

  return (
    <div className="flow-tab vw ui-scope">
      <div className="vw-bar" role="toolbar" aria-label="Flow">
        {run ? (
          <Button disabled={run.cancelling} onClick={() => void cancelFlow()} title="Stop the flow (its processes are killed)">
            <icons.Square size={14} aria-hidden="true" />
            {run.cancelling ? "Cancelling..." : "Cancel"}
          </Button>
        ) : (
          <Button variant="primary" disabled={model.steps.length === 0} onClick={() => void runFlow()} title="Run every step">
            <icons.Play size={14} aria-hidden="true" />
            Run flow
          </Button>
        )}
        <Button variant="icon" label="Reload the steps" title="Reload the steps from indie.toml" disabled={run !== null} onClick={() => void loadFlow()}>
          <icons.RefreshCw size={14} aria-hidden="true" />
        </Button>
        {info?.pdk && (
          <span className="vw-dim">
            {info.flow} on {info.pdk}
          </span>
        )}
        <span className="vw-spacer" />
        <Button aria-pressed={showOptimization} onClick={() => setShowOptimization((open) => !open)}>
          {showOptimization ? "Flow steps" : "Optimization"}
        </Button>
        <span aria-live="polite">{status && <StatusPill status={status.pill}>{status.text}</StatusPill>}</span>
      </div>

      {info?.banner && (
        <div className="vw-notice vw-notice--learning" role="note" data-class={info.pdk_class ?? undefined}>
          <icons.GraduationCap size={14} aria-hidden="true" />
          {info.banner}
        </div>
      )}
      {infoError && (
        <div className="vw-notice vw-notice--error" role="alert">
          <icons.CircleAlert size={14} aria-hidden="true" />
          <span>{infoError}</span>
          <span className="vw-spacer" />
          <Button disabled={run !== null} onClick={() => void loadFlow()}>
            <icons.RefreshCw size={14} aria-hidden="true" />
            Reload the steps
          </Button>
        </div>
      )}
      {error && (
        <div className="vw-notice vw-notice--error" role="alert">
          <icons.CircleAlert size={14} aria-hidden="true" />
          {error}
        </div>
      )}
      {info?.note && (
        <div className="vw-notice">
          <icons.Info size={14} aria-hidden="true" />
          {info.note}
        </div>
      )}

      {showOptimization ? <OptimizationPanel key={root} root={root} /> : <div className="flow-body">
        {model.steps.length > 0 ? (
          <GraphView />
        ) : loading ? (
          <div className="vw-state" role="status">
            <EmptyState icon={<icons.LoaderCircle size={32} className="vw-spin" />} title="Reading the flow steps" hint="Looking at indie.toml and the PDK." />
          </div>
        ) : (
          !infoError && (
            <div className="vw-state">
              <EmptyState
                icon={<icons.Workflow size={32} />}
                title="No steps to show"
                hint="This project's flow has no steps. Check the flow settings in indie.toml, then reload."
                action={
                  <Button variant="primary" onClick={() => void loadFlow()}>
                    <icons.RefreshCw size={14} aria-hidden="true" />
                    Reload the steps
                  </Button>
                }
              />
            </div>
          )
        )}
      </div>}
    </div>
  );
}
