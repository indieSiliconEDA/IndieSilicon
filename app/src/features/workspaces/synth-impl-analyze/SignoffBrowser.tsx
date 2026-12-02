// The Analyze browser: the signoff checks of the latest run, by kind and corner, with their state.
// Choosing one shows it on the signoff page and in the inspector (the selection store of the signoff
// feature). Rule 5: this view shows check states only; the readiness verdict, when there is one,
// is the signoff page's banner, derived from `manufacturing_ready` by the core.

import { useEffect } from "react";

import { runCommand } from "../../../core/registry.ts";
import { Button, EmptyState, icons } from "../../../ui/index.ts";
import { loadSignoff, signoffStore, useSignoff } from "../../signoff/api.ts";
import { selectCheck, selectedCheck, useSelection, visibleGroups } from "../../signoff/selection.ts";
import { KIND_LABEL } from "../../signoff/types.ts";
import type { Check } from "../../signoff/types.ts";
import { useProjectRoot } from "../../project/api.ts";
import { CheckStateWord } from "./StateWord.tsx";
import "./workspace.css";

export function SignoffBrowser() {
  const root = useProjectRoot();
  const report = useSignoff((s) => s.report);
  const loading = useSignoff((s) => s.loading);
  const error = useSignoff((s) => s.error);
  const sel = useSelection();

  useEffect(() => {
    const s = signoffStore.get();
    if (root && !s.report && !s.loading) void loadSignoff();
  }, [root]);

  if (!root) return <EmptyState icon={<icons.ShieldCheck size={24} />} title="No project open" hint="Open a project to read its signoff checks." />;

  const current = report ? selectedCheck(report, sel) : undefined;
  const pick = (c: Check) => {
    selectCheck(c.kind, c.scope);
    void runCommand("signoff.open"); // brings the page forward
  };

  return (
    <div className="ws" role="group" aria-label="Signoff">
      <div className="ws__head">
        <h2 className="ws__title">Signoff</h2>
        <Button variant="icon" label="Read the reports again" disabled={loading} onClick={() => void loadSignoff()}>
          <icons.RotateCcw size={14} aria-hidden="true" />
        </Button>
      </div>
      {error && (
        <div className="ws__error" role="alert">
          {error}
        </div>
      )}
      {report ? (
        <>
          <p className="ws__note ws__section ws__mono" title={report.run_dir}>
            Run {report.run_dir.split(/[\/]/).filter(Boolean).pop()}
          </p>
          {visibleGroups(report).map((g) => (
            <section key={g.kind} className="ws__section" aria-label={KIND_LABEL[g.kind]}>
              <h3 className="ws__heading">{KIND_LABEL[g.kind]}</h3>
              <ul className="ws__list">
                {g.checks.map((c) => (
                  <li key={`${c.kind}:${c.scope ?? ""}`} className="ws-row" data-selected={c === current}>
                    <button type="button" className="ws-row__main" aria-pressed={c === current} title={c.summary} onClick={() => pick(c)}>
                      <CheckStateWord status={c.status} />
                      <span className="ws-row__name">{c.scope ?? KIND_LABEL[c.kind]}</span>
                    </button>
                  </li>
                ))}
              </ul>
            </section>
          ))}
        </>
      ) : (
        !error && (
          <EmptyState
            icon={<icons.ShieldCheck size={24} />}
            title={loading ? "Reading the reports" : "No signoff results yet"}
            hint="Signoff reads the reports of the latest flow run."
            action={
              <Button variant="primary" disabled={loading} onClick={() => void loadSignoff()}>
                Read reports
              </Button>
            }
          />
        )
      )}
    </div>
  );
}
