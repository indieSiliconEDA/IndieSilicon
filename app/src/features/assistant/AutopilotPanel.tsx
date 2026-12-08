import { useEffect, useState } from "react";

import { relativeTo, resolveAgainst } from "../../core/paths.ts";
import { Button, Card, KeyValueList, ProgressBar, StatusPill, icons } from "../../ui/index.ts";
import type { Status } from "../../ui/index.ts";
import { openFile } from "../editor/api.ts";
import { Notice } from "../panel/Notice.tsx";
import { useProject, useProjectRoot } from "../project/api.ts";
import { useProjectStatus } from "../stages/api.ts";
import type { TreeNode } from "../../ipc/index.ts";
import { decideBatch, newRun, openModelManager, openMonitor, runError, startRun, stopRun, useModel, useRun } from "./api.ts";
import { STEP_LABEL, STEP_WORD, budgetRows, elapsed, nextAction } from "./run.ts";
import type { RunState, StepView } from "./run.ts";
import { Readiness } from "./Readiness.tsx";
import { openRun as openDockRun, refreshRuns } from "../runs/dock.ts";
import { UnifiedDiff } from "./UnifiedDiff.tsx";
import { stateOf } from "./view.ts";
import { useStore } from "../../core/store.ts";

export const LEARNING_WORDS = "Predictive PDK, not manufacturable";

/** A clock that ticks once a second while `active`, for the elapsed times. Events carry their own timestamps. */
function useNow(active: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [active]);
  return now;
}

const STEP_ICON: Record<StepView["state"], { Icon: typeof icons.Circle; tone: Status }> = {
  pending: { Icon: icons.CircleDashed, tone: "neutral" },
  running: { Icon: icons.LoaderCircle, tone: "info" },
  ok: { Icon: icons.CircleCheck, tone: "ok" },
  failed: { Icon: icons.CircleX, tone: "error" },
  skipped: { Icon: icons.SkipForward, tone: "neutral" },
};

/** `sim/20261208-153000` from `.../runs/sim/20261208-153000`: the id the dock's Runs and Logs use. */
export function stepRunId(runDir: string): string | null {
  const parts = runDir.replace(/\\/g, "/").split("/").filter(Boolean);
  return parts.length >= 2 ? parts.slice(-2).join("/") : null;
}

/** Lint, sim, formal, synth, flow, signoff: an icon and a word each, the attempts and the time. */
export function Timeline({ run, now }: { run: RunState; now: number }) {
  return (
    <ol className="asst-steps" aria-label="Pipeline steps" data-testid="asst-timeline">
      {run.steps.map((s) => {
        const { Icon, tone } = STEP_ICON[s.state];
        const ms = s.state === "running" && s.startedMs ? now - s.startedMs : s.durationMs;
        const row = (
          <>
            <Icon size={16} aria-hidden="true" className={s.state === "running" ? "asst-spin" : undefined} />
            <span className="asst-step__name">{STEP_LABEL[s.step]}</span>
            <StatusPill status={tone}>{STEP_WORD[s.state]}</StatusPill>
            <span className="asst-muted asst-step__meta">{[s.attempts > 0 ? `run ${s.attempts}` : "", ms != null && s.state !== "pending" ? elapsed(ms) : ""].filter(Boolean).join(" · ")}</span>
            {s.summary && <span className="asst-step__sum">{s.summary}</span>}
          </>
        );
        // A step that ran has a run folder: clicking shows its log (the errors and FAIL lines) in the dock.
        const id = s.runDir && s.state !== "running" ? stepRunId(s.runDir) : null;
        return id ? (
          <li key={s.step}>
            <button type="button" className={`asst-step asst-step--${s.state} asst-step--link`} title={`Show the ${STEP_LABEL[s.step].toLowerCase()} log`} onClick={() => void refreshRuns().then(() => openDockRun(id))}>
              {row}
            </button>
          </li>
        ) : (
          <li key={s.step} className={`asst-step asst-step--${s.state}`}>
            {row}
          </li>
        );
      })}
    </ol>
  );
}

function ApprovalCard({ run }: { run: RunState }) {
  const batch = run.pending;
  const [openAll, setOpenAll] = useState(false);
  if (!batch) return null;
  const what = batch.purpose === "write" ? "The model wrote these files" : `The model proposes a repair${batch.step ? ` for ${STEP_LABEL[batch.step].toLowerCase()}` : ""}`;
  return (
    <section className="asst-card asst-approval" aria-label="Proposed files" data-testid="asst-approval">
      <h3 className="asst-h">
        <icons.FileText size={14} aria-hidden="true" /> {what}: waiting for your approval
      </h3>
      <p className="asst-muted">Nothing is written until you approve. Approving writes all {batch.files.length} file{batch.files.length === 1 ? "" : "s"} of this batch; rejecting stops the run.</p>
      <ul className="asst-files">
        {batch.files.map((f) => (
          <li key={f.path}>
            <details open={openAll || batch.files.length === 1} key={String(openAll)}>
              <summary>
                <span className="asst-mono">{f.path}</span> <StatusPill status="info">{f.new_file ? "New file" : "Change"}</StatusPill>
              </summary>
              {f.rationale && <p className="asst-muted">{f.rationale}</p>}
              <UnifiedDiff path={f.path} diff={f.diff} />
            </details>
          </li>
        ))}
      </ul>
      <div className="asst-actions">
        <Button variant="primary" onClick={() => void decideBatch(batch.batch, "approve")}>
          <icons.Check size={14} aria-hidden="true" />
          Approve all ({batch.files.length})
        </Button>
        <Button onClick={() => void decideBatch(batch.batch, "reject")}>
          <icons.X size={14} aria-hidden="true" />
          Reject
        </Button>
        <Button variant="ghost" onClick={() => setOpenAll(!openAll)} aria-pressed={openAll}>
          Review each
        </Button>
        <Button variant="ghost" onClick={() => void decideBatch(batch.batch, "pending")} title="Stop here without writing anything; the run is left waiting for approval">
          Decide later
        </Button>
      </div>
    </section>
  );
}

function ReportLinks({ run }: { run: RunState }) {
  const root = useProjectRoot();
  const paths = run.finished?.report_paths ?? [];
  if (!root || paths.length === 0) return null;
  return (
    <ul className="asst-links" aria-label="Run folders and reports">
      {paths.map((p) => {
        const isFile = /\.[a-z0-9]+$/i.test(p);
        return (
          <li key={p}>
            <span className="asst-mono">{p}</span>
            <Button variant="ghost" onClick={() => void openFile(resolveAgainst(root, isFile ? p : `${p}/log.txt`))}>
              {isFile ? "Open" : "Open log"}
            </Button>
          </li>
        );
      })}
    </ul>
  );
}

/** What stopped the run, what was tried, and what to do next. */
function Stopped({ run }: { run: RunState }) {
  const stop = run.stop;
  if (!stop) return null;
  const tried = run.steps.filter((s) => s.attempts > 0);
  return (
    <div className="asst-stack" data-testid="asst-stopped">
      <Notice kind={stop.reason === "cancelled" || stop.reason === "waiting_for_approval" || stop.reason === "rejected" ? "info" : "error"} title={stop.message} next={nextAction(stop.reason, stop.step)} />
      {(tried.length > 0 || run.repairs > 0) && (
        <>
          <p className="asst-eyebrow">What was tried</p>
          <ul className="asst-tried">
            {tried.map((s) => (
              <li key={s.step}>
                {STEP_LABEL[s.step]}: {s.attempts} run{s.attempts === 1 ? "" : "s"}, {STEP_WORD[s.state]}
                {s.summary ? ` (${s.summary})` : ""}
              </li>
            ))}
            {run.repairs > 0 && (
              <li>
                {run.repairs} repair{run.repairs === 1 ? "" : "s"} proposed by the model
              </li>
            )}
          </ul>
        </>
      )}
      {run.refused.length > 0 && (
        <>
          <p className="asst-eyebrow">Files the engine refused</p>
          <ul className="asst-tried">
            {run.refused.map((r) => (
              <li key={r} className="asst-mono">
                {r}
              </li>
            ))}
          </ul>
        </>
      )}
    </div>
  );
}

const OUTCOME: Record<string, { tone: Status; text: string }> = {
  succeeded: { tone: "ok", text: "Finished: all steps passed" },
  failed: { tone: "error", text: "Stopped: a step failed" },
  budget_exhausted: { tone: "warn", text: "Stopped: budget used up" },
  waiting_for_approval: { tone: "info", text: "Waiting for approval" },
  rejected: { tone: "info", text: "Rejected: nothing written" },
  cancelled: { tone: "info", text: "Stopped by you" },
};

function Report({ run }: { run: RunState }) {
  const learning = run.pdkKind === "learning";
  const done = run.finished;
  if (run.error) {
    return (
      <Notice kind="error" title="The run could not start.">
        {run.error}
      </Notice>
    );
  }
  if (!done) return null;
  const out = OUTCOME[done.outcome] ?? { tone: "neutral" as Status, text: done.outcome };
  return (
    <Card title="Result" actions={<StatusPill status={out.tone}>{out.text}</StatusPill>}>
      <div className="asst-stack" data-testid="asst-report">
        {learning && <StatusPill status="learning">{LEARNING_WORDS}</StatusPill>}
        <p className="asst-report">{done.report}</p>
        <Stopped run={run} />
        <ReportLinks run={run} />
        {!learning && done.next_step && (
          <Notice kind="info" title="Next step: prepare a package (Fab PDK only)">
            {done.next_step.note}. You start it yourself in a terminal: <span className="asst-mono">{done.next_step.command}</span>
          </Notice>
        )}
        <div className="asst-actions">
          <Button variant="primary" onClick={newRun}>
            New run
          </Button>
        </div>
      </div>
    </Card>
  );
}

function Budgets({ run }: { run: RunState }) {
  const rows = budgetRows(run);
  if (rows.length === 0) return null;
  return <KeyValueList items={rows.map((r) => ({ label: r.label, value: `${r.used} of ${r.max}` }))} />;
}

function verilogFiles(nodes: TreeNode[], root: string, out: string[] = []): string[] {
  for (const n of nodes) {
    if (n.kind === "dir") {
      if (!n.name.startsWith(".") && n.name !== "runs" && n.name !== "build") verilogFiles(n.children ?? [], root, out);
    } else if (/\.(v|sv|vh|svh)$/i.test(n.name)) out.push(relativeTo(root, n.path).replace(/\\/g, "/"));
  }
  return out;
}

function FilePicker({ legend, files, picked, onChange }: { legend: string; files: string[]; picked: string[]; onChange: (next: string[]) => void }) {
  return (
    <fieldset className="asst-fieldset">
      <legend>{legend}</legend>
      {files.length === 0 && <p className="asst-muted">No Verilog files found in this project.</p>}
      {files.map((f) => (
        <label key={f} className="asst-check">
          <input type="checkbox" checked={picked.includes(f)} onChange={(e) => onChange(e.target.checked ? [...picked, f] : picked.filter((x) => x !== f))} />
          <span className="asst-mono">{f}</span>
        </label>
      ))}
    </fieldset>
  );
}

function StartForm() {
  const project = useProject();
  const err = useStore(runError);
  const status = useModel((s) => s.status);
  const [mode, setMode] = useState<"describe" | "files">("describe");
  const [prompt, setPrompt] = useState("");
  const [rtl, setRtl] = useState<string[]>([]);
  const [tb, setTb] = useState<string[]>([]);
  const [repair, setRepair] = useState(false);
  const [approveAll, setApproveAll] = useState(false);
  const root = project.info?.root ?? null;
  const files = root ? verilogFiles(project.tree, root) : [];
  const needsModel = mode === "describe" || repair;
  const ready = status ? stateOf(status) : null;
  const valid = !!root && (mode === "describe" ? prompt.trim().length > 0 : rtl.length > 0);
  // Why the button is off, said next to it.
  const why = !root ? "Open a project first." : mode === "describe" ? (prompt.trim() ? null : "Describe the block first.") : rtl.length ? null : "Tick at least one RTL file.";
  const run = () =>
    void startRun(mode === "describe" ? { prompt: prompt.trim(), approve_all: approveAll } : { rtl, tb: tb.length ? tb : undefined, repair, approve_all: approveAll });
  return (
    <form
      className="asst-stack pf"
      aria-label="Start an autopilot run"
      onSubmit={(e) => {
        e.preventDefault();
        if (valid) run();
      }}
    >
      <fieldset className="asst-fieldset asst-mode">
        <legend>What should the autopilot work on?</legend>
        <label className="asst-check">
          <input type="radio" name="asst-mode" checked={mode === "describe"} onChange={() => setMode("describe")} />
          <span>Describe a block and let the model write it</span>
        </label>
        <label className="asst-check">
          <input type="radio" name="asst-mode" checked={mode === "files"} onChange={() => setMode("files")} />
          <span>Use my own RTL files</span>
        </label>
      </fieldset>
      {mode === "describe" ? (
        <div className="pf-field">
          <label htmlFor="asst-prompt">Describe the block you want</label>
          <textarea id="asst-prompt" rows={4} value={prompt} placeholder="A UART transmitter, 8N1, with a parameterized baud divider" onChange={(e) => setPrompt(e.target.value)} />
          <p className="pf-hint">The model writes the RTL and a testbench. You approve the files before anything is written.</p>
        </div>
      ) : (
        <div className="asst-stack">
          <FilePicker legend="RTL files" files={files} picked={rtl} onChange={setRtl} />
          <details>
            <summary>Testbench files (optional)</summary>
            <FilePicker legend="Testbench files" files={files} picked={tb} onChange={setTb} />
          </details>
          <label className="asst-check">
            <input type="checkbox" checked={repair} onChange={(e) => setRepair(e.target.checked)} />
            <span>If a step fails, let the model propose fixes (you still approve them)</span>
          </label>
        </div>
      )}
      {root && <Readiness root={root} writesDesign={mode === "describe"} refreshKey={project.info} />}
      {needsModel && ready && ready.tone !== "ok" && (
        <Notice kind="warn" title={`The assistant model is not ready: ${ready.text}.`} next="Open the model picker to set it up, then run again." action={<Button onClick={openModelManager}>Open the model picker</Button>} />
      )}
      <label className="asst-check">
        <input type="checkbox" checked={approveAll} onChange={(e) => setApproveAll(e.target.checked)} />
        <span>Approve all automatically for this run</span>
      </label>
      {approveAll && (
        <Notice kind="warn" title="Files will be written without asking you." role="alert">
          Every file the model proposes (Verilog files only) is written at once. This choice is recorded in the run. Leave it off to review each proposal.
        </Notice>
      )}
      {err && (
        <Notice kind="error" title="The run did not start.">
          {err}
        </Notice>
      )}
      <div className="asst-actions">
        <Button variant="primary" disabled={!valid} onClick={run}>
          <icons.Play size={14} aria-hidden="true" />
          Run autopilot
        </Button>
        {why && <span className="asst-muted">{why}</span>}
        {!root && <span className="asst-muted">Open a project first.</span>}
      </div>
    </form>
  );
}

/** The autopilot: describe a block (or pick your own RTL), watch the fixed pipeline run, approve the files. */
export function AutopilotPanel() {
  const run = useRun((s) => s);
  const projectStatus = useProjectStatus();
  const active = run.phase === "starting" || run.phase === "running" || run.phase === "awaiting_approval";
  const now = useNow(run.phase === "running");
  const learning = run.pdkKind === "learning" || (run.pdkKind === null && projectStatus.pdk_class === "learning");
  const end = run.endedMs ?? now;
  return (
    <div className="pv pf asst-auto" data-testid="autopilot-panel">
      <div className="pv__head">
        <h2 className="pv__title">Autopilot</h2>
        {learning && <StatusPill status="learning">{LEARNING_WORDS}</StatusPill>}
      </div>
      <div className="asst-auto__body">
        <p className="asst-muted">
          A fixed pipeline: lint, simulation, formal, synthesis, flow, signoff. The model only writes and repairs RTL; it never decides what runs next and writes nothing without your approval.
        </p>
        {run.approveAll && (
          <Notice kind="warn" title="Automatic approval is on for this run." role="alert">
            Files the model proposes are written without asking you. It is recorded in the run.
          </Notice>
        )}
        {run.phase === "idle" && <StartForm />}
        {run.phase !== "idle" && (
          <div className="asst-stack">
            <div className="asst-run-head">
              <span>
                <strong>{run.prompt ?? "Your own files"}</strong>
                {run.model && (
                  <span className="asst-muted">
                    {" "}
                    · {run.provider} <span className="asst-mono">{run.model}</span>
                  </span>
                )}
              </span>
              {run.startedMs && <span className="asst-muted">{elapsed(end - run.startedMs)}</span>}
              <span className="asst-run-head__actions">
                <Button onClick={openMonitor} title="Watch what the model writes and which tools it calls, live">
                  <icons.Bot size={12} aria-hidden="true" />
                  Monitor
                </Button>
                {active && (
                  <Button onClick={() => void stopRun()}>
                    <icons.Square size={12} aria-hidden="true" />
                    Stop
                  </Button>
                )}
              </span>
            </div>
            {run.phase === "starting" && (
              <>
                <ProgressBar label="Starting the autopilot" />
                <p className="asst-muted">Starting...</p>
              </>
            )}
            <ApprovalCard run={run} />
            <Report run={run} />
            {run.steps.length > 0 && <Timeline run={run} now={now} />}
            {run.asking && (
              <p className="asst-muted" role="status">
                <icons.LoaderCircle size={14} aria-hidden="true" className="asst-spin" /> Asking the model to {run.asking.purpose === "write" ? "write the design" : `repair ${run.asking.step ?? "the design"}`}...
              </p>
            )}
            {run.repair && run.phase === "running" && (
              <p className="asst-muted" role="status">
                Repair {run.repair.n} of {run.repair.of} for {STEP_LABEL[run.repair.step].toLowerCase()}.
              </p>
            )}
            <Budgets run={run} />
          </div>
        )}
      </div>
    </div>
  );
}
