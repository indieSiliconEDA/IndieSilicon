// The right-hand inspectors of Design and Verify. Design describes the file in the active editor; Verify
// describes the test, step or problem the user selected (selection.ts). Everything shown comes from stores
// the features already keep (open buffers, outline, problems, test results, project_status).

import type { ReactNode } from "react";

import { layoutStore, showActivity, showBottomPanel } from "../../../core/layout.ts";
import { pathKey, relativeTo, resolveAgainst } from "../../../core/paths.ts";
import { runCommand, useContributions } from "../../../core/registry.ts";
import { useStore } from "../../../core/store.ts";
import { tabsStore } from "../../../core/tabs.ts";
import { Button, EmptyState, KeyValueList, StatusPill, icons } from "../../../ui/index.ts";
import type { Status } from "../../../ui/index.ts";
import { getBuffer } from "../../editor/api.ts";
import { outlineStore } from "../../editor/lsp/outline.ts";
import { openHome } from "../../home/api.ts";
import { DASH, when } from "../../home/format.ts";
import { openWaveform, waveformActionFor } from "../../waveform/api.ts";
import { openProblem, useProblems } from "../../problems/api.ts";
import type { Problem } from "../../problems/api.ts";
import { pickAndOpenProject, useProjectRoot } from "../../project/api.ts";
import { useRuns } from "../../runs/api.ts";
import { useProjectStatus } from "../../stages/api.ts";
import { formatDuration, openFailure, openWaveformFor, useTests, waveformFor } from "../../tests/api.ts";
import type { TestEntry } from "../../tests/api.ts";
import { selectProblem, useSubject } from "./selection.ts";
import { STATE, VERIFY_TASKS } from "./tasks.ts";
import "./design-verify.css";

const MODULE_KIND = 2; // LSP SymbolKind.Module

const bytes = (n: number): string => (n < 1024 ? `${n} B` : `${(n / 1024).toFixed(1)} KB`);

function Panel({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="dv-insp ui-scope">
      <h2 className="dv-insp__title">{title}</h2>
      {children}
    </div>
  );
}

// ---- Design ----------------------------------------------------------------------------

export function DesignInspector() {
  const { tabs, activeId } = useStore(tabsStore);
  const root = useProjectRoot();
  const problems = useProblems();
  const outline = useStore(outlineStore);
  const explorerOpen = useStore(layoutStore, (s) => s.leftActivity === "project");
  const tab = tabs.find((t) => t.id === activeId && t.kind === "file");

  if (!tab) {
    return (
      <Panel title="File">
        <EmptyState
          icon={<icons.FileText size={20} aria-hidden="true" />}
          title="No file open"
          hint={root ? "Open a file from the Explorer to see its details." : "Open a project to start designing."}
          action={
            !root ? (
              <Button variant="primary" onClick={() => void pickAndOpenProject()}>
                Open project folder
              </Button>
            ) : activeId === "home" ? (
              explorerOpen ? undefined : <Button onClick={() => showActivity("left", "project")}>Show the Explorer</Button>
            ) : (
              <Button onClick={openHome} title="Open the project dashboard">
                Dashboard
              </Button>
            )
          }
        />
      </Panel>
    );
  }
  const path = String(tab.params?.["path"] ?? "");
  const key = String(tab.params?.["key"] ?? pathKey(path));
  const text = getBuffer(key)?.savedText;
  // Module names only when the language server's outline already covers this file; ports are not parsed here.
  const modules = outline.path === path ? outline.items.filter((i) => i.kind === MODULE_KIND).map((i) => i.name) : [];
  const mine = problems.filter((p) => p.file && pathKey(resolveAgainst(root ?? "", p.file)) === key);

  return (
    <Panel title={tab.title}>
      <KeyValueList
        items={[
          { label: "Path", value: <span className="dv-insp__path">{root ? relativeTo(root, path) : path}</span> },
          { label: "Size on disk", value: text === undefined ? DASH : bytes(new TextEncoder().encode(text).length) },
          ...(modules.length > 0 ? [{ label: modules.length === 1 ? "Module" : "Modules", value: modules.join(", ") }] : []),
        ]}
      />
      <h3 className="dv-insp__sub">Problems in this file ({mine.length})</h3>
      {mine.length === 0 ? (
        <p className="dv-insp__note">None. Lint results and live diagnostics for this file appear here.</p>
      ) : (
        <ul className="dv-insp__list">
          {mine.map((p) => (
            <li key={p.id}>
              <button
                type="button"
                className="dv-insp__item"
                onClick={() => {
                  selectProblem(p);
                  openProblem(p);
                }}
              >
                <strong>{p.severity}</strong>
                {p.line ? ` line ${p.line}: ` : ": "}
                {p.message}
              </button>
            </li>
          ))}
        </ul>
      )}
    </Panel>
  );
}

// ---- Verify ----------------------------------------------------------------------------

const PHASE: Record<TestEntry["phase"], { status: Status; text: string }> = {
  idle: { status: "neutral", text: "Not run" },
  queued: { status: "info", text: "Queued" },
  running: { status: "info", text: "Running" },
  pass: { status: "ok", text: "Passed" },
  fail: { status: "error", text: "Failed" },
  error: { status: "error", text: "Error" },
  skip: { status: "neutral", text: "Skipped" },
};

function TestDetails({ id }: { id: string }) {
  const entry = useTests((s) => s.entries.find((e) => e.id === id));
  useTests((s) => s.lastWaves); // the waveform a run left changes what can be opened
  useRuns((s) => s.latest["sim"]);
  const root = useProjectRoot();
  if (!entry) return <NothingSelected />;
  const phase = PHASE[entry.phase];
  const failed = entry.phase === "fail" || entry.phase === "error";
  const file = entry.failFile ?? entry.file;
  const line = entry.failFile ? entry.failLine : entry.line;
  const where = file ? `${root ? relativeTo(root, file) : file}${line ? `:${line}` : ""}` : DASH;
  const wave = waveformFor(entry);
  return (
    <Panel title={entry.kind === "sim" ? `Testbench ${entry.name}` : entry.name}>
      <KeyValueList
        items={[
          { label: "Result", value: <StatusPill status={phase.status}>{phase.text}</StatusPill> },
          { label: "Duration", value: formatDuration(entry.durationMs) || DASH },
          { label: "Location", value: <span className="dv-insp__path">{where}</span> },
          ...(entry.seed !== undefined ? [{ label: "Seed", value: String(entry.seed) }] : []),
        ]}
      />
      {entry.message && <pre className="dv-insp__message">{entry.message}</pre>}
      <div className="dv-insp__actions">
        <Button variant={wave ? "primary" : "secondary"} disabled={!wave} aria-describedby={wave ? undefined : "dv-nowave"} onClick={() => openWaveformFor(entry)}>
          Open waveform
        </Button>
        {failed && file && <Button onClick={() => void openFailure(entry)}>Open failure in editor</Button>}
      </div>
      {!wave && (
        <p id="dv-nowave" className="dv-insp__note">
          No waveform from the last run. Turn on Waveform in the Tests view and run again.
        </p>
      )}
    </Panel>
  );
}

function CheckDetails({ id }: { id: string }) {
  const status = useProjectStatus();
  const problems = useProblems();
  const record = useRuns((s) => s.latest[id]);
  const task = VERIFY_TASKS.find((t) => t.id === id);
  const check = status.stages.find((s) => s.stage === "verify")?.checks.find((c) => c.id === id);
  if (!task) return <NothingSelected />;
  const state = STATE[check?.state ?? "not_run"];
  return (
    <Panel title={task.label}>
      <KeyValueList
        items={[
          { label: "State", value: <StatusPill status={state.status}>{state.text}</StatusPill> },
          { label: "Summary", value: record?.summary || DASH },
          { label: "Last run", value: check?.run ?? DASH },
          { label: "Finished", value: when(check?.finished_at) },
          { label: "Diagnostics", value: String(problems.filter((p) => p.op === id).length) },
        ]}
      />
      <div className="dv-insp__actions">
        <Button onClick={() => showBottomPanel("messages")}>Open in Messages</Button>
      </div>
    </Panel>
  );
}

function ProblemDetails({ problem }: { problem: Problem }) {
  const root = useProjectRoot();
  const where = problem.file ? `${root ? relativeTo(root, problem.file) : problem.file}${problem.line ? `:${problem.line}` : ""}` : DASH;
  const status: Status = problem.severity === "error" ? "error" : problem.severity === "warning" ? "warn" : "info";
  return (
    <Panel title="Problem">
      <KeyValueList
        items={[
          { label: "Severity", value: <StatusPill status={status}>{problem.severity}</StatusPill> },
          { label: "Source", value: `${problem.tool}${problem.code ? ` ${problem.code}` : ""} (${problem.op})` },
          { label: "Location", value: <span className="dv-insp__path">{where}</span> },
        ]}
      />
      <pre className="dv-insp__message">{problem.message}</pre>
      <div className="dv-insp__actions">
        <Button disabled={!problem.file} onClick={() => openProblem(problem)}>
          Open in editor
        </Button>
      </div>
    </Panel>
  );
}

function NothingSelected() {
  const root = useProjectRoot();
  const busy = useRuns((s) => s.current !== null);
  const hasLint = useContributions("commands").some((c) => c.id === "run.lint");
  const sim = useRuns((s) => s.latest["sim"]);
  const lastWaves = useTests((s) => s.lastWaves);
  const wavePath = lastWaves?.path ?? waveformActionFor(sim)?.path;
  return (
    <Panel title="Details">
      <EmptyState
        icon={<icons.FlaskConical size={20} aria-hidden="true" />}
        title="Nothing selected"
        hint={
          !root
            ? "Open a project, then select a test or a verify step."
            : wavePath
              ? "The last simulation left a waveform. Open it, or select a test, a verify step or a problem to see its details."
              : "Select a test to open its waveform, or a verify step or a problem to see its details."
        }
        action={
          !root ? (
            <Button variant="primary" onClick={() => void pickAndOpenProject()}>
              Open project folder
            </Button>
          ) : wavePath ? (
            <Button variant="primary" onClick={() => openWaveform(wavePath)}>
              Open waveform
            </Button>
          ) : hasLint ? (
            <Button variant="primary" disabled={busy} onClick={() => void runCommand("run.lint")}>
              Run lint
            </Button>
          ) : undefined
        }
      />
      {root && busy && <p className="dv-insp__note">Another run is in progress.</p>}
    </Panel>
  );
}

export function VerifyInspector() {
  const subject = useSubject();
  if (!subject) return <NothingSelected />;
  if (subject.kind === "test") return <TestDetails id={subject.id} />;
  if (subject.kind === "check") return <CheckDetails id={subject.id} />;
  return <ProblemDetails problem={subject.problem} />;
}
