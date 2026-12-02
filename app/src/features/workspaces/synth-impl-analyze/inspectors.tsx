// The right-hand inspectors of Synthesize, Implement and Analyze. Each describes the current
// selection of its stage's viewer: schematic cell or net, flow step, signoff check. The selections
// live in the viewers' own stores (schematicStore.selected, flowStore.selected, signoff selection),
// so the browser, the viewer and the inspector cannot disagree. Nothing here computes a result.

import { useState } from "react";
import type { ReactNode } from "react";

import { relativeTo } from "../../../core/paths.ts";
import { runCommand } from "../../../core/registry.ts";
import { openTab } from "../../../core/tabs.ts";
import { Button, EmptyState, KeyValueList, StatusPill, icons } from "../../../ui/index.ts";
import type { Status } from "../../../ui/index.ts";
import { openFile } from "../../editor/api.ts";
import { cancelFlow, runFlow, useFlow } from "../../flow/api.ts";
import { StepLogDialog } from "../../flow/StepLog.tsx";
import { STATE_LABEL, formatDuration, formatNumber, metricLabel, metricUnit } from "../../flow/model.ts";
import type { StepState } from "../../flow/types.ts";
import { DASH } from "../../home/format.ts";
import { getProjectRoot, useProjectRoot } from "../../project/api.ts";
import { SCHEMATIC_TAB_ID, SCHEMATIC_TAB_KIND, currentModule, openSchematic, openSourceOf, useSchematic } from "../../schematic/api.ts";
import { displayModuleName, lookupItem } from "../../schematic/model.ts";
import { explainCheck, loadSignoff, useSignoff } from "../../signoff/api.ts";
import { checkLabel } from "../../signoff/model.ts";
import { selectedCheck, useSelection } from "../../signoff/selection.ts";
import { KIND_LABEL } from "../../signoff/types.ts";
import type { Box, CheckStatus } from "../../signoff/types.ts";
import { checkFacts, layoutTarget } from "./checkSubject.ts";
import { openModule } from "./SynthesisBrowser.tsx";
import "./workspace.css";

function Subject({ kind, title, children }: { kind: string; title: string; children: ReactNode }) {
  return (
    <div className="ws-inspector ui-scope">
      <div>
        <div className="ws-inspector__kind">{kind}</div>
        <h2>{title}</h2>
      </div>
      {children}
    </div>
  );
}

const NoProject = () => (
  <EmptyState
    icon={<icons.FolderOpen size={24} />}
    title="No project open"
    hint="Open a project first."
    action={
      <Button variant="primary" onClick={() => void runCommand("project.open")}>
        Open project
      </Button>
    }
  />
);

// ---- Synthesize: the selected schematic cell, port or net ---------------------------------

export function SynthesisInspector() {
  const root = useProjectRoot();
  const data = useSchematic((s) => s.data);
  const selected = useSchematic((s) => s.selected);
  const module = useSchematic((s) => currentModule(s));
  const building = useSchematic((s) => s.status === "running");
  if (!root) return <NoProject />;

  if (!data || !module || !selected) {
    return (
      <EmptyState
        icon={<icons.Network size={24} />}
        title="Nothing selected"
        hint={data ? "Click a cell, port or net in the schematic." : "Build the schematic, then click a cell or net."}
        action={
          data ? (
            <Button variant="primary" onClick={() => openTab({ id: SCHEMATIC_TAB_ID, kind: SCHEMATIC_TAB_KIND, title: "Schematic" })}>
              Show the schematic
            </Button>
          ) : (
            <Button variant="primary" disabled={building} onClick={() => void openSchematic()}>
              {building ? "Building..." : "Build schematic"}
            </Button>
          )
        }
      />
    );
  }

  const net = selected.kind === "net" ? module.nets.find((n) => n.name === selected.name) : undefined;
  const item = selected.kind === "cell" ? lookupItem(module, selected.name) : undefined;
  const src = (net ?? item)?.src[0];
  const rows: { label: string; value: ReactNode }[] = [{ label: "Module", value: displayModuleName(module.name) }];
  let kind = selected.kind === "net" ? "Net" : "Cell";
  let instanceOf: string | null = null;
  if (net) {
    rows.push({ label: "Bits", value: net.bits.length });
  } else if (item && "direction" in item) {
    kind = "Port";
    rows.push({ label: "Direction", value: item.direction }, { label: "Width", value: item.width });
  } else if (item) {
    instanceOf = item.instance_of;
    // an instance's type is its module's raw Yosys name: show the readable one only
    rows.push(instanceOf ? { label: "Instance of", value: displayModuleName(instanceOf) } : { label: "Type", value: item.type });
  }
  rows.push({ label: "Source", value: src ? `${src.file}:${src.line}` : "none (Yosys made it)" });

  return (
    <Subject kind={kind} title={selected.name}>
      <KeyValueList items={rows} />
      <div className="ws__actions">
        <Button disabled={!src} title={src ? "Open the source line in the editor" : "This object has no source location"} onClick={() => void openSourceOf(selected.name, selected.kind)}>
          Show in editor
        </Button>
        {instanceOf && <Button onClick={() => openModule(instanceOf)}>Open module</Button>}
      </div>
    </Subject>
  );
}

// ---- Implement: the selected flow step ----------------------------------------------------

/** "Likely cause" / "Try ..." lines of the core's explain output, when a step's log or problems carry them. */
export function explainLines(log: string[], problems: string[]): string[] {
  return [...log, ...problems].filter((l) => /^\s*(Likely cause|Try )/.test(l)).map((l) => l.trim());
}

const STEP_PILL: Record<StepState, Status> = { pending: "neutral", running: "info", ok: "ok", warn: "warn", fail: "error", skipped: "neutral" };

export function StepInspector() {
  const root = useProjectRoot();
  const [logOpen, setLogOpen] = useState(false);
  const selected = useFlow((s) => s.selected);
  const steps = useFlow((s) => s.model.steps);
  const nodes = useFlow((s) => s.model.nodes);
  const runDir = useFlow((s) => s.model.runDir);
  const skip = useFlow((s) => s.skip);
  const run = useFlow((s) => s.run);
  if (!root) return <NoProject />;

  const step = steps.find((s) => s.id === selected);
  const node = step ? nodes[step.id] : undefined;
  if (!step || !node) {
    return (
      <EmptyState
        icon={<icons.ListChecks size={24} />}
        title="No step selected"
        hint="Choose a step in the Tasks list or the flow graph."
        action={
          run ? (
            <Button disabled={run.cancelling} onClick={() => void cancelFlow()}>
              {run.cancelling ? "Cancelling..." : "Cancel the run"}
            </Button>
          ) : (
            <Button variant="primary" disabled={steps.length === 0} onClick={() => void runFlow()}>
              Run flow
            </Button>
          )
        }
      />
    );
  }

  const state: StepState = skip.includes(step.id) && node.state === "pending" ? "skipped" : node.state;
  const logPath = node.artifacts.find((a) => a.kind === "log")?.path ?? (runDir ? `${runDir.replace(/[\\/]+$/, "")}/log.txt` : null);
  const metrics = Object.entries(node.metrics);
  const problems = node.diagnostics.map((d) => d.message);
  const explain = explainLines(node.log, problems);
  return (
    <Subject kind="Flow step" title={step.name}>
      <KeyValueList
        items={[
          { label: "State", value: <StatusPill status={STEP_PILL[state]}>{STATE_LABEL[state]}</StatusPill> },
          { label: "Runtime", value: node.durationMs !== null ? formatDuration(node.durationMs) : DASH },
          { label: "Step", value: <span className="ws__mono">{step.id}</span> },
          { label: "Optional", value: step.optional ? "yes" : "no" },
          ...(metrics.length > 0
            ? metrics.map(([key, v]) => ({ label: metricLabel(key), value: `${formatNumber(v)}${metricUnit(key) ? ` ${metricUnit(key)}` : ""}` }))
            : [{ label: "Metrics", value: "none reported" }]),
        ]}
      />
      {problems.length > 0 && (
        <section aria-label="Problems">
          <h3 className="ws__heading">Problems ({problems.length})</h3>
          <ul className="ws-issues">
            {problems.slice(0, 3).map((p, i) => (
              <li key={i}>{p}</li>
            ))}
          </ul>
        </section>
      )}
      {explain.length > 0 && (
        <section aria-label="Known cause">
          <h3 className="ws__heading">Known cause</h3>
          <ul className="ws-issues">
            {explain.map((l, i) => (
              <li key={i}>{l}</li>
            ))}
          </ul>
        </section>
      )}
      <section aria-label="Log">
        <h3 className="ws__heading">Log</h3>
        <p className="ws__note ws__mono">{logPath ? relativeTo(getProjectRoot() ?? "", logPath) : "No log yet."}</p>
        <div className="ws__actions">
          <Button disabled={!logPath} onClick={() => logPath && void openFile(logPath)}>
            Open log
          </Button>
          <Button onClick={() => setLogOpen(true)}>View log tail</Button>
        </div>
        {logOpen && <StepLogDialog stepId={step.id} onClose={() => setLogOpen(false)} />}
      </section>
    </Subject>
  );
}

// ---- Analyze: the selected signoff check --------------------------------------------------

const CHECK_PILL: Record<CheckStatus, { status: Status; text: string }> = {
  pass: { status: "ok", text: "Pass" },
  fail: { status: "error", text: "Fail" },
  not_run: { status: "neutral", text: "Not run" },
};

/** The layout callbacks are the ones the signoff page gets (wired in signoff/index.tsx). */
export function CheckInspector({ onShowInLayout, onShowPathInLayout }: { onShowInLayout?: (rule: string, box: Box) => void; onShowPathInLayout?: (pins: string[]) => void }) {
  const root = useProjectRoot();
  const report = useSignoff((s) => s.report);
  const loading = useSignoff((s) => s.loading);
  const sel = useSelection();
  if (!root) return <NoProject />;

  const check = report ? selectedCheck(report, sel) : undefined;
  if (!report || !check) {
    return (
      <EmptyState
        icon={<icons.ShieldCheck size={24} />}
        title="No check to show"
        hint="Signoff reads the reports of the latest flow run."
        action={
          <Button variant="primary" disabled={loading} onClick={() => void loadSignoff()}>
            {loading ? "Reading..." : "Read reports"}
          </Button>
        }
      />
    );
  }

  const { facts, issues } = checkFacts(check);
  const target = layoutTarget(check);
  const canShow = target !== null && (target.kind === "drc" ? !!onShowInLayout : !!onShowPathInLayout);
  const show = () => {
    if (target?.kind === "drc") onShowInLayout?.(target.rule, target.box);
    else if (target?.kind === "path") onShowPathInLayout?.(target.pins);
  };
  const pill = CHECK_PILL[check.status];
  return (
    <Subject kind="Signoff check" title={checkLabel(check, KIND_LABEL[check.kind])}>
      <KeyValueList items={[{ label: "State", value: <StatusPill status={pill.status}>{pill.text}</StatusPill> }, ...facts]} />
      <p className="ws__note">{check.summary}</p>
      {issues.length > 0 && (
        <section aria-label="Top issues">
          <h3 className="ws__heading">Top issues</h3>
          <ul className="ws-issues">
            {issues.map((l, i) => (
              <li key={i}>{l}</li>
            ))}
          </ul>
        </section>
      )}
      <div className="ws__actions">
        <Button onClick={() => void explainCheck(check)} title="Ask the AI assistant about this check">
          Explain
        </Button>
        <Button disabled={!canShow} title={canShow ? "Show it in the layout viewer" : "Nothing in this check points at the layout"} onClick={show}>
          Show in layout
        </Button>
      </div>
    </Subject>
  );
}
