import { normalizePath, relativeTo } from "../../core/paths.ts";
import { Button, EmptyState, ProgressBar, icons } from "../../ui/index.ts";
import { openFile } from "../editor/api.ts";
import { Notice } from "../panel/Notice.tsx";
import { pickAndOpenProject, useProjectRoot } from "../project/api.ts";
import { useRuns } from "../runs/api.ts";
import { useTests } from "../tests/api.ts";
import { formatPct, runCoverage, toggleCoverage, useCoverage } from "./api.ts";

/** The side bar view: the switch, the total, a run button and the per-file percentages. */
export function CoverageView() {
  const root = useProjectRoot();
  const { report, shown, loading, message } = useCoverage((s) => s);
  const testsBusy = useTests((s) => s.run !== null);
  const runsBusy = useRuns((s) => s.current !== null);
  const busy = testsBusy || runsBusy;
  const simulator = useTests((s) => s.listing?.sim?.simulator);
  const hasSim = useTests((s) => s.listing?.sim != null);

  if (!root) {
    return (
      <div className="pv pf">
        <div className="pv__head">
          <h2 className="pv__title">Coverage</h2>
        </div>
        <EmptyState
          icon={<icons.ShieldCheck size={28} aria-hidden="true" />}
          title="Open a project to see coverage."
          hint="Coverage is measured by running the testbench of a project."
          action={
            <Button variant="primary" onClick={() => void pickAndOpenProject()}>
              Open project folder
            </Button>
          }
        />
      </div>
    );
  }

  const runButton = (
    <Button variant={report ? "secondary" : "primary"} disabled={busy || !hasSim} onClick={() => void runCoverage()} title="Compile and run the [sim] testbench with line and toggle coverage">
      <icons.Play size={14} aria-hidden="true" />
      Run Sim with coverage
    </Button>
  );

  return (
    <div className="pv pf">
      <div className="pv__head">
        <h2 className="pv__title">Coverage</h2>
      </div>
      <div className="cov-view__body">
        <label className="cov-view__switch" title="Marks in the editor (hit and never hit) and a percentage per file in the project tree">
          <input type="checkbox" checked={shown} disabled={loading} onChange={() => void toggleCoverage()} /> Show coverage
        </label>
        {!hasSim && <p className="pf-hint">The project has no [sim] section, so there is no testbench to measure.</p>}
        {hasSim && simulator === "icarus" && (
          <p className="pf-hint">
            Coverage needs Verilator: set <code>simulator = &quot;verilator&quot;</code> under [sim] in indie.toml.
          </p>
        )}
        {loading && <ProgressBar label="Reading coverage" />}
        {message && (
          <Notice kind="error" title="Coverage did not finish." next="Fix the cause above, then run the simulation with coverage again.">
            {message}
          </Notice>
        )}
        {report ? (
          <>
            {runButton}
            <div>
              <div className="cov-view__total" aria-label="Total line coverage">
                {formatPct(report.total_pct)}
              </div>
              <div className="cov-view__from" title={report.run_dir}>
                total line coverage, from {root ? relativeTo(root, normalizePath(report.run_dir)) : report.run_dir}
              </div>
            </div>
            <div className="cov-view__files" role="list" aria-label="Coverage per file">
              {report.files.map((f) => (
                <button key={f.path} type="button" role="listitem" className="cov-file" title={f.path} onClick={() => void openFile(f.path)}>
                  <span className="cov-file__name">{root ? relativeTo(root, normalizePath(f.path)) : f.path}</span>
                  <span className="cov-file__pct">{formatPct(f.line_pct)}</span>
                  <span className="cov-file__bar">
                    <span className="cov-file__fill" style={{ width: `${Math.min(100, Math.max(0, f.line_pct))}%` }} />
                  </span>
                </button>
              ))}
            </div>
          </>
        ) : (
          !loading && (
            <EmptyState
              icon={<icons.ShieldCheck size={28} aria-hidden="true" />}
              title="No coverage data yet"
              hint="Run the testbench with coverage to see which lines were hit, in the editor and the file tree."
              action={runButton}
            />
          )
        )}
      </div>
    </div>
  );
}
