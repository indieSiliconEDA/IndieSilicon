// The Tiny Tapeout tab (ADR-021): one button proposes the files, the person approves the diffs, the
// app commits them (no push) and builds the submission package. Shown only for Fab PDKs (rule 5).

import { Button, EmptyState, icons } from "../../ui/index.ts";
import { UnifiedDiff } from "../assistant/UnifiedDiff.tsx";
import { Notice } from "../panel/Notice.tsx";
import { useProjectRoot } from "../project/api.ts";
import { approveExport, cancelExport, prepareExport, revealPackage, setRemote, shareExport, useTt } from "./api.ts";

import "../viewer-chrome.css";
import "./tinytapeout.css";

export function TinyTapeoutTab() {
  const root = useProjectRoot();
  const s = useTt();

  if (!root || s.root !== root || !s.status) {
    return (
      <div className="vw ui-scope">
        <div className="vw-state" role="status">
          {s.error ? <Notice kind="error" title="Could not read the project">{s.error}</Notice> : <EmptyState title="Open a project first" />}
        </div>
      </div>
    );
  }
  // Rule 5: a project whose PDK changed to a Learning one gets no shuttle wording at all.
  if (!s.status.supported) {
    return (
      <div className="vw ui-scope">
        <div className="vw-state" role="status">
          <EmptyState title="Not available for this project" hint={`This export needs one of sky130A, ihp-sg13g2 or gf180mcuD; the project uses ${s.status.pdk ?? "no PDK"}.`} />
        </div>
      </div>
    );
  }

  const running = s.phase === "preparing" || s.phase === "applying" || s.phase === "exporting";
  return (
    <div className="tt-tab vw ui-scope">
      <div className="tt-body">
        <h2 className="tt-title">Export to Tiny Tapeout</h2>
        <p className="tt-lead">Makes the project ready for a Tiny Tapeout repository. Nothing is pushed or submitted: you push the repository and submit on tinytapeout.com yourself.</p>

        <details className="tt-how" open>
          <summary>How to do it</summary>
          <ol>
            <li>On github.com, create an empty repository for this design (no README), and paste its address below.</li>
            <li>
              Click <b>Export to Tiny Tapeout</b>. The app wraps your design on Tiny Tapeout's pins (<code>tt_um_</code> wrapper), writes <code>info.yaml</code>, commits to git on your computer, runs
              Tiny Tapeout's own build and precheck, and makes a package. The first run downloads Tiny Tapeout's tools and can take a while. git must know your name and email.
            </li>
            <li>
              Push the project to your repository: in the project folder run <code>git push -u origin main</code> (or <code>master</code>, whichever branch it is on).
            </li>
            <li>
              Copy <code>.github/workflows/gds.yaml</code> from Tiny Tapeout's official template repository into yours. Their check runs there, and its result is the one that counts.
            </li>
            <li>Submit the repository at app.tinytapeout.com. Check the shuttle's deadline and price on tinytapeout.com first.</li>
          </ol>
        </details>

        <label className="tt-field">
          <span>GitHub repository for this design</span>
          <input
            className="vw-input"
            type="url"
            placeholder="https://github.com/you/your-design"
            value={s.remote}
            disabled={running || s.phase === "review"}
            onChange={(e) => setRemote(e.target.value)}
          />
        </label>

        {(s.phase === "idle" || s.phase === "done" || s.phase === "failed") && (
          <div className="tt-actions">
            <Button variant="primary" onClick={() => void prepareExport()} disabled={!s.remote.trim()}>
              <icons.Upload size={16} /> Export to Tiny Tapeout
            </Button>
          </div>
        )}

        {s.phase === "preparing" && (
          <>
            <EmptyState icon={<icons.LoaderCircle size={32} className="vw-spin" />} title="Reading the design" hint="Synthesizing to find the ports and clocks." />
            <div className="tt-actions">
              <Button onClick={() => void cancelExport()}>Cancel</Button>
            </div>
          </>
        )}

        {s.phase === "review" && s.prepared && (
          <section className="tt-review" aria-label="Changes to approve">
            <h3>
              Top module <code>{s.prepared.name}</code>
            </h3>
            {s.prepared.mapping.length > 0 && (
              <ul className="tt-mapping" aria-label="Pin mapping">
                {s.prepared.mapping.map((m) => (
                  <li key={m}>
                    <code>{m}</code>
                  </li>
                ))}
              </ul>
            )}
            {s.prepared.edits.length === 0 && <p>No files change.</p>}
            {s.prepared.edits.map((e) => (
              <div key={e.path} className="tt-edit">
                <p className="tt-why">{e.rationale}</p>
                <UnifiedDiff path={e.path} diff={e.unified_diff} />
              </div>
            ))}
            <Notice kind="info">
              Approving writes these files and commits the whole project to git with <code>origin</code> set to {s.prepared.remote}. Nothing is pushed.
            </Notice>
            <div className="tt-actions">
              <Button variant="primary" onClick={() => void approveExport()}>
                Approve and export
              </Button>
              <Button onClick={() => void cancelExport()}>Cancel</Button>
            </div>
          </section>
        )}

        {(s.phase === "applying" || s.phase === "exporting") && (
          <section className="tt-progress" aria-label="Progress">
            <ol className="tt-steps">
              <li>{s.phase === "applying" ? "Committing the files" : "Files committed"}</li>
              {s.steps.map((step, i) => (
                <li key={i}>{step}</li>
              ))}
            </ol>
            {s.phase === "exporting" && (
              <div className="tt-actions">
                <Button onClick={() => void cancelExport()}>Cancel</Button>
              </div>
            )}
          </section>
        )}

        {s.phase === "done" && s.outcome && (
          <Notice
            kind={s.outcome.ready.ready ? "ok" : "warn"}
            title={s.outcome.ready.ready ? "Package built" : "Package built, with problems"}
            next="Push the repository to GitHub, check that its Actions pass, then submit it on tinytapeout.com."
            action={
              <>
                <Button onClick={() => void revealPackage()}>Open folder</Button>
                <Button onClick={() => void shareExport()}>Share to community</Button>
              </>
            }
          >
            <code>{s.outcome.package}</code>
            {[...s.outcome.ready.blockers, ...s.outcome.ready.notes].map((b) => (
              <p key={b}>{b}</p>
            ))}
            {s.error && <p role="alert">{s.error}</p>}
          </Notice>
        )}

        {s.phase === "failed" && s.error && (
          <Notice kind="error" title="The export stopped">
            {s.error}
          </Notice>
        )}

        {s.log.length > 0 && (
          <pre className="tt-log" aria-label="Log" tabIndex={0}>
            {s.log.slice(-40).join("\n")}
          </pre>
        )}
      </div>
    </div>
  );
}
