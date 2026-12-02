import { Fragment } from "react";

import { setStage, useStage } from "../core/layout.ts";
import { openDialog } from "../core/dialogs.ts";
import { STAGES } from "../core/stages.ts";
import type { Stage } from "../core/stages.ts";
import { useProjectStatus } from "../features/stages/api.ts";
import type { StageState } from "../features/stages/types.ts";
import { Button, StatusPill, icons } from "../ui/index.ts";
import type { Status } from "../ui/index.ts";

const ICON: Record<Stage, icons.IconType> = { design: icons.Pencil, verify: icons.FlaskConical, synthesize: icons.Cpu, implement: icons.Layers, analyze: icons.ChartLine };

// The pill carries the state as an icon shape and a word; colour only adds to it.
const STATE: Record<StageState, { status: Status; text: string }> = {
  not_run: { status: "neutral", text: "Not run" },
  ok: { status: "ok", text: "Passing" },
  warn: { status: "warn", text: "Warnings" },
  fail: { status: "error", text: "Failing" },
};

/** The five stages in flow order. Each shows the state the core reports for it. */
export function StageBar() {
  const stage = useStage();
  const status = useProjectStatus();
  return (
    <div className="stagebar">
      <nav className="stagebar__stages" aria-label="Stages">
        {STAGES.map((s, i) => {
          const st = status.stages.find((x) => x.stage === s.id);
          const state = STATE[st?.state ?? "not_run"];
          const Icon = ICON[s.id];
          return (
            <Fragment key={s.id}>
              {i > 0 && <icons.ChevronRight className="stagebar__arrow" size={16} aria-hidden="true" />}
              <button
                type="button"
                className="stage-btn"
                aria-current={stage === s.id ? "step" : undefined}
                aria-keyshortcuts={`Alt+${i + 1}`}
                title={`${st?.summary ? `${st.summary}. ` : ""}Alt+${i + 1}`}
                onClick={() => setStage(s.id)}
              >
                <span className="stage-btn__head">
                  <Icon size={16} aria-hidden="true" />
                  {s.label}
                </span>
                <StatusPill status={state.status}>{state.text}</StatusPill>
              </button>
            </Fragment>
          );
        })}
      </nav>
      <Button variant="icon" label="Command palette (Ctrl+K)" onClick={() => openDialog("palette")}>
        <icons.Search size={16} aria-hidden="true" />
      </Button>
    </div>
  );
}
