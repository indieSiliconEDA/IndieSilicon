// The Implement browser: the flow as a checklist (Quartus-style Tasks) with the live state of the
// current or last run, and Run to here / Rerun from here / Skip per step. The commands are the ones
// the flow graph's menu calls (`runFlow`, `toggleSkip`), with the same rules (`stepActions`).
// The run history of the flow (existing view) follows below.

import { useEffect } from "react";

import { runCommand } from "../../../core/registry.ts";
import { Button, EmptyState, ProgressBar, icons } from "../../../ui/index.ts";
import { stepActions } from "../../flow/actions.ts";
import { ClockForm } from "../../flow/ClockForm.tsx";
import { cancelFlow, loadFlow, runFlow, selectStep, toggleSkip, useFlow } from "../../flow/api.ts";
import { HistoryView } from "../../flow/HistoryView.tsx";
import { STATE_LABEL, formatDuration } from "../../flow/model.ts";
import type { StepState } from "../../flow/types.ts";
import { useProjectRoot } from "../../project/api.ts";
import { StepStateWord } from "./StateWord.tsx";
import "./workspace.css";

export function TasksPanel() {
  const root = useProjectRoot();
  const steps = useFlow((s) => s.model.steps);
  const nodes = useFlow((s) => s.model.nodes);
  const skip = useFlow((s) => s.skip);
  const run = useFlow((s) => s.run);
  const selected = useFlow((s) => s.selected);
  const hasHistory = useFlow((s) => s.history.length > 0);
  const error = useFlow((s) => s.error);
  const infoError = useFlow((s) => s.infoError);
  const note = useFlow((s) => s.info?.note ?? null);
  const outcome = useFlow((s) => s.model.outcome);

  useEffect(() => {
    // Reads the step list of the project (nothing runs).
    if (root) void loadFlow();
  }, [root]);

  if (!root) {
    return (
      <EmptyState
        icon={<icons.ListChecks size={24} />}
        title="No project open"
        hint="Open a project to see the steps of its flow."
        action={
          <Button variant="primary" onClick={() => void runCommand("project.open")}>
            Open project
          </Button>
        }
      />
    );
  }

  const running = run !== null;
  const done = steps.filter((s) => ["ok", "warn", "skipped"].includes(nodes[s.id]?.state ?? "pending")).length;

  return (
    <div className="ws" role="group" aria-label="Flow tasks">
      <div className="ws__head">
        <h2 className="ws__title">Tasks</h2>
        {running ? (
          <Button disabled={run.cancelling} onClick={() => void cancelFlow()} title="Stop the flow (its processes are killed)">
            <icons.Square size={14} aria-hidden="true" /> {run.cancelling ? "Cancelling..." : "Cancel"}
          </Button>
        ) : (
          <Button variant="primary" disabled={steps.length === 0} onClick={() => void runFlow()} title="Run every step">
            <icons.Play size={14} aria-hidden="true" /> Run flow
          </Button>
        )}
      </div>
      {running && <ProgressBar label="Flow progress" value={steps.length ? (done / steps.length) * 100 : 0} />}
      <p className="ws__note ws__section" role="status">
        {running ? `Running: ${done} of ${steps.length} steps done` : outcome ? (outcome.cancelled ? "Cancelled" : `${outcome.ok ? "Finished" : "Failed"}: ${outcome.summary}`) : steps.length > 0 ? `${steps.length} steps, not run yet` : ""}
      </p>
      {(infoError || error) && (
        <div className="ws__error" role="alert">
          {infoError ?? error}
        </div>
      )}
      {!running && <ClockForm />}
      {steps.length === 0 && !infoError && <p className="ws__note ws__section">{note ?? "This project has no flow steps."}</p>}
      <ol className="ws__list" aria-label="Flow steps">
        {steps.map((step) => {
          const node = nodes[step.id];
          const skipped = skip.includes(step.id);
          const state: StepState = skipped && (node?.state ?? "pending") === "pending" ? "skipped" : (node?.state ?? "pending");
          const rules = stepActions(step, steps, { running, hasHistory });
          const ms = node?.durationMs ?? null;
          return (
            <li key={step.id} className="ws-row" data-selected={selected === step.id} data-state={state}>
              <button type="button" className="ws-row__main" aria-current={selected === step.id ? "true" : undefined} title={step.description || undefined} onClick={() => selectStep(step.id)}>
                <StepStateWord state={state} text={STATE_LABEL[state]} />
                <span className="ws-row__name">{step.name}</span>
                <span className="ws-row__meta">{ms !== null ? formatDuration(ms) : step.optional ? "optional" : ""}</span>
              </button>
              <span className="ws-row__tools">
                <Button variant="icon" label={`Run to ${step.name}`} disabled={rules.runTo.disabled} title={rules.runTo.reason ?? `Run to here: ${step.name}`} onClick={() => void runFlow({ to: step.id })}>
                  <icons.Play size={14} aria-hidden="true" />
                </Button>
                <Button variant="icon" label={`Rerun from ${step.name}`} disabled={rules.rerunFrom.disabled} title={rules.rerunFrom.reason ?? `Rerun from here: ${step.name}`} onClick={() => void runFlow({ from: step.id })}>
                  <icons.RotateCcw size={14} aria-hidden="true" />
                </Button>
                <Button
                  variant="icon"
                  label={skipped ? `Include ${step.name} again` : `Skip ${step.name}`}
                  disabled={rules.skip.disabled}
                  title={rules.skip.reason ?? (skipped ? "Include this step again" : "Skip this step")}
                  aria-pressed={step.optional ? skipped : undefined}
                  onClick={() => toggleSkip(step.id)}
                >
                  <icons.SkipForward size={14} aria-hidden="true" />
                </Button>
              </span>
            </li>
          );
        })}
      </ol>
    </div>
  );
}

/** The Flow activity's side bar: the checklist, then the run history. */
export function TasksView() {
  return (
    <div className="ws ws--stack">
      <TasksPanel />
      <HistoryView />
    </div>
  );
}
