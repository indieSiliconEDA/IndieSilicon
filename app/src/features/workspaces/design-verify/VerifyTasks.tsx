// The Verify stage's left browser: one row per verify step with the last state the core reported
// (`project_status`, never computed here), a Run button wired to the app's own command, and the row
// selects the step for the inspector.

import type { KeyboardEvent } from "react";

import { runCommand, useContributions } from "../../../core/registry.ts";
import { Button, StatusPill, icons } from "../../../ui/index.ts";
import { when } from "../../home/format.ts";
import { useProjectRoot } from "../../project/api.ts";
import { useRuns } from "../../runs/api.ts";
import { useProjectStatus } from "../../stages/api.ts";
import { useTests } from "../../tests/api.ts";
import { selectCheck, useSubject } from "./selection.ts";
import { STATE, VERIFY_TASKS } from "./tasks.ts";
import "./design-verify.css";

/** Arrow keys move between the rows (each row's main button stays a normal tab stop). */
function moveFocus(e: KeyboardEvent<HTMLUListElement>): void {
  const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
  if (!step) return;
  const rows = [...e.currentTarget.querySelectorAll<HTMLButtonElement>(".vt-row__main")];
  const at = rows.findIndex((r) => r === document.activeElement);
  rows[at + step]?.focus();
  e.preventDefault();
}

export function VerifyTasks() {
  const root = useProjectRoot();
  const status = useProjectStatus();
  const commands = useContributions("commands");
  const runBusy = useRuns((s) => s.current !== null);
  const testsBusy = useTests((s) => s.run !== null);
  const busy = runBusy || testsBusy;
  const subject = useSubject();
  const verify = status.stages.find((s) => s.stage === "verify");
  const blocked = !root ? "Open a project first." : busy ? "Another run is in progress." : null;

  return (
    <div className="sidebar-body vt ui-scope">
      <div className="vt__head">
        <h2 className="vt__title">Verify tasks</h2>
        {verify?.summary && <p className="vt__summary">{verify.summary}</p>}
        {blocked && (
          <p id="vt-blocked" className="vt__summary" role="status">
            {blocked}
          </p>
        )}
      </div>
      <ul className="vt__list" aria-label="Verify steps" onKeyDown={moveFocus}>
        {VERIFY_TASKS.map((t) => {
          const check = verify?.checks.find((c) => c.id === t.id);
          const state = STATE[check?.state ?? "not_run"];
          const hasCommand = !!t.command && commands.some((c) => c.id === t.command);
          const cliReason = hasCommand ? null : `Run it from the CLI: ${t.cli}`;
          const selected = subject?.kind === "check" && subject.id === t.id;
          return (
            <li key={t.id} className={`vt-row${selected ? " vt-row--selected" : ""}`}>
              <button type="button" className="vt-row__main" aria-pressed={selected} onClick={() => selectCheck(t.id)}>
                <span className="vt-row__label">{t.label}</span>
                <StatusPill status={state.status}>{state.text}</StatusPill>
                {check?.finished_at && <span className="vt-row__when">{when(check.finished_at)}</span>}
              </button>
              <Button
                variant="icon"
                label={`Run ${t.label}`}
                disabled={!hasCommand || blocked !== null}
                aria-describedby={cliReason ? `vt-reason-${t.id}` : blocked ? "vt-blocked" : undefined}
                onClick={() => void runCommand(t.command!)}
              >
                <icons.Play size={14} aria-hidden="true" />
              </Button>
              {cliReason && (
                <p id={`vt-reason-${t.id}`} className="vt-row__reason">
                  {cliReason}
                </p>
              )}
            </li>
          );
        })}
      </ul>
    </div>
  );
}
