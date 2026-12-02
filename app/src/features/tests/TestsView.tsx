import { useEffect, useMemo, useRef, useState } from "react";

import { normalizePath, relativeTo } from "../../core/paths.ts";
import { Button, EmptyState, ProgressBar, icons } from "../../ui/index.ts";
import { Notice } from "../panel/Notice.tsx";
import { pickAndOpenProject, useProjectRoot } from "../project/api.ts";
import { useRuns } from "../runs/api.ts";
import {
  cancelTests,
  formatDuration,
  openFailure,
  openWaveformFor,
  refreshTests,
  runFailedTests,
  runSimEntry,
  runTests,
  runWithWaveform,
  setWaves,
  summarize,
  useTests,
  waveformFor,
} from "./api.ts";
import type { TestEntry } from "./api.ts";
import { phaseWord } from "./phase.ts";
import { StatusIcon } from "./StatusIcon.tsx";
import { FAILING } from "./types.ts";
import { selectTest, useSubject } from "../workspaces/design-verify/selection.ts";

/** `tests/test_counter.py:42`, relative to the project when inside it. */
function location(root: string | null, file: string | undefined, line: number | undefined): string {
  if (!file) return "";
  const shown = root ? relativeTo(root, normalizePath(file)) : normalizePath(file);
  return line ? `${shown}:${line}` : shown;
}

function EntryRow({ entry, expanded, toggle, busy }: { entry: TestEntry; expanded: boolean; toggle: () => void; busy: boolean }) {
  const root = useProjectRoot();
  // Re-render when the waveform that a run left changes.
  useTests((s) => s.lastWaves);
  useRuns((s) => s.latest["sim"]);
  const failed = FAILING.includes(entry.phase);
  const hasDetails = failed || (entry.phase === "skip" && !!entry.message);
  const wave = waveformFor(entry);
  const subject = useSubject();
  const selected = subject?.kind === "test" && subject.id === entry.id;
  const where = location(root, entry.failFile ?? entry.file, entry.failLine ?? entry.line);
  const label = entry.kind === "sim" ? `Testbench ${entry.name}` : entry.name;

  return (
    <div className={`tests-row tests-row--${entry.phase}`} role="treeitem" aria-expanded={hasDetails ? expanded : undefined} aria-selected={selected}>
      <div className="tests-row__head">
        <button type="button" className="tests-row__main" onClick={() => {
            selectTest(entry.id);
            if (hasDetails) toggle();
            else void openFailure(entry);
          }}
          title={where || undefined}>
          <StatusIcon phase={entry.phase} />
          <span className="tests-row__name">{label}</span>
          {entry.expectFail && <span className="tests-tag">expect fail</span>}
          {entry.parametrized && <span className="tests-tag">params</span>}
          {entry.dynamic && <span className="tests-tag">not in discovery</span>}
          <span className="tests-row__word" aria-hidden="true">
            {phaseWord(entry.phase)}
          </span>
          <span className="tests-row__time">{formatDuration(entry.durationMs)}</span>
        </button>
        <Button
          variant="icon"
          className="tests-row__run"
          label={`Run ${label}`}
          disabled={busy || entry.skip}
          onClick={() => void (entry.kind === "sim" ? runSimEntry() : runTests({ names: [entry.id] }))}
        >
          <icons.Play size={13} aria-hidden="true" />
        </Button>
      </div>
      {hasDetails && expanded && (
        <div className="tests-details">
          {entry.message && <pre className="tests-details__message">{entry.message}</pre>}
          {failed && where && (
            <Button variant="ghost" className="tests-details__where" onClick={() => void openFailure(entry)}>
              {where}
            </Button>
          )}
          {entry.seed !== undefined && <div className="tests-details__seed">seed {entry.seed}</div>}
          {failed && (
            <div className="tests-details__actions">
              {wave && (
                <Button variant="ghost" onClick={() => openWaveformFor(entry)} title="Opens the waveform of the last run in the viewer">
                  Open waveform
                </Button>
              )}
              {entry.kind === "cocotb" && (
                <Button variant="ghost" disabled={busy} onClick={() => void runWithWaveform(entry)} title="Reruns this test with a waveform dump, then opens it">
                  Run with waveform
                </Button>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function Group({ title, entries, collapsed, toggle, busy }: { title: string; entries: TestEntry[]; collapsed: Set<string>; toggle: (id: string) => void; busy: boolean }) {
  return (
    <div className="tests-group" role="group" aria-label={title}>
      <div className="tests-group__title">
        <icons.FlaskConical size={12} aria-hidden="true" />
        {title}
      </div>
      {entries.map((e) => (
        // Failures start expanded; the user's choice is remembered as "collapsed" ids.
        <EntryRow key={e.id} entry={e} expanded={!collapsed.has(e.id)} toggle={() => toggle(e.id)} busy={busy} />
      ))}
    </div>
  );
}

function OutputBox() {
  const output = useTests((s) => s.output);
  const running = useTests((s) => s.run !== null);
  const scroller = useRef<HTMLPreElement | null>(null);
  useEffect(() => {
    const el = scroller.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [output]);
  if (output.length === 0) return null;
  return (
    <details className="tests-output" open={running}>
      <summary>Output ({output.length} lines)</summary>
      <pre ref={scroller} className="tests-output__text">
        {output.join("\n")}
      </pre>
    </details>
  );
}

/** The side bar view: toolbar, summary, the test tree and the output of the last run. */
export function TestsView() {
  const root = useProjectRoot();
  const { entries, listing, listError, loading, run, banner, waves } = useTests((s) => ({
    entries: s.entries,
    listing: s.listing,
    listError: s.listError,
    loading: s.loading,
    run: s.run,
    banner: s.banner,
    waves: s.waves,
  }));
  const busyElsewhere = useRuns((s) => s.current !== null);
  const [collapsed, setCollapsed] = useState<Set<string>>(() => new Set());
  const busy = run !== null || busyElsewhere;

  // Look again whenever the view is opened: tests are added and files edited outside the app's knowledge.
  useEffect(() => {
    if (root) void refreshTests();
  }, [root]);

  const cocotb = useMemo(() => entries.filter((e) => e.kind === "cocotb"), [entries]);
  const sim = useMemo(() => entries.filter((e) => e.kind === "sim"), [entries]);
  const modules = useMemo(() => {
    const by = new Map<string, TestEntry[]>();
    for (const e of cocotb) by.set(e.module, [...(by.get(e.module) ?? []), e]);
    return [...by.entries()];
  }, [cocotb]);
  const summary = summarize(entries);
  const hasFailed = entries.some((e) => e.kind === "cocotb" && FAILING.includes(e.phase));
  const toggle = (id: string) =>
    setCollapsed((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  if (!root) {
    return (
      <div className="pv pf tests">
        <div className="pv__head">
          <h2 className="pv__title">Tests</h2>
        </div>
        <EmptyState
          icon={<icons.FlaskConical size={28} aria-hidden="true" />}
          title="Open a project to see its tests."
          hint="Tests belong to a project: cocotb modules and the plain testbench of its indie.toml."
          action={
            <Button variant="primary" onClick={() => void pickAndOpenProject()}>
              Open project folder
            </Button>
          }
        />
      </div>
    );
  }

  return (
    <div className="pv pf tests">
      <div className="pv__head">
        <h2 className="pv__title">Tests</h2>
        {run ? (
          <Button variant="icon" label="Cancel the test run" disabled={run.cancelling} onClick={() => void cancelTests()}>
            <icons.Square size={14} aria-hidden="true" />
          </Button>
        ) : (
          <>
            <Button variant="icon" label="Run all tests" disabled={busy || cocotb.length === 0} onClick={() => void runTests()}>
              <icons.Play size={14} aria-hidden="true" />
            </Button>
            <Button variant="icon" label="Run failed tests" title="Run the failed tests again" disabled={busy || !hasFailed} onClick={() => void runFailedTests()}>
              <icons.RotateCcw size={14} aria-hidden="true" />
            </Button>
          </>
        )}
        <Button variant="icon" label="Refresh tests" title="Look for tests again" disabled={loading || run !== null} onClick={() => void refreshTests()}>
          <icons.RefreshCw size={14} aria-hidden="true" />
        </Button>
      </div>

      <div className="tests-options">
        <label title="Dump a waveform during cocotb runs ([test] waves, for this run only)">
          <input type="checkbox" checked={waves} aria-describedby="tests-waves-hint" onChange={(e) => setWaves(e.target.checked)} /> Waveform
        </label>
        <span className="tests-summary" aria-live="polite">
          {run ? (run.cancelling ? "cancelling..." : "running...") : summary.total === 0 ? "" : `${summary.passed} passed${summary.failed ? `, ${summary.failed} failed` : ""}${summary.skipped ? `, ${summary.skipped} skipped` : ""}`}
        </span>
      </div>

      <p id="tests-waves-hint" className="pf-hint tests-hint">
        Save a waveform when a test runs, so you can open it afterwards.
      </p>

      {banner && (
        <div className="pv__pad">
          <Notice kind="error" title="The test run did not finish." next="Read the message, fix the cause, then run the tests again.">
            {banner}
          </Notice>
        </div>
      )}
      {listError && (
        <div className="pv__pad">
          <Notice
            kind="error"
            title="Could not list the tests."
            next="Check the [test] section of indie.toml, then look again."
            action={
              <Button disabled={loading || run !== null} onClick={() => void refreshTests()}>
                Look again
              </Button>
            }
          >
            {listError}
          </Notice>
        </div>
      )}
      {loading && entries.length === 0 && (
        <div className="pv__pad">
          <ProgressBar label="Looking for tests" />
        </div>
      )}

      <div className="tests-tree" role="tree" aria-label="Tests">
        {modules.map(([module, list]) => (
          <Group key={module} title={module} entries={list} collapsed={collapsed} toggle={toggle} busy={busy} />
        ))}
        {sim.length > 0 && <Group title="Testbench ([sim])" entries={sim} collapsed={collapsed} toggle={toggle} busy={busy} />}
      </div>

      {listing && entries.length === 0 && (
        <>
          <EmptyState
            icon={<icons.FlaskConical size={28} aria-hidden="true" />}
            title="No tests found."
            hint="cocotb tests live in tests/test_*.py (see [test] in indie.toml); a plain testbench needs a [sim] section."
            action={
              <Button disabled={loading} onClick={() => void refreshTests()}>
                Look again
              </Button>
            }
          />
          {listing.cocotb_note && <p className="pf-hint pv__pad">{listing.cocotb_note}</p>}
        </>
      )}
      {listing && entries.length > 0 && !listing.cocotb && listing.cocotb_note && (
        <p className="pf-hint pv__pad">
          {listing.cocotb_note.startsWith("No [test] section") ? "cocotb tests are optional. Add a [test] section to indie.toml to list them here." : `cocotb: ${listing.cocotb_note}`}
        </p>
      )}
      <OutputBox />
    </div>
  );
}
