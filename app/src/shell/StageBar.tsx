import { setStage, useStage } from "../core/layout.ts";
import { openDialog } from "../core/dialogs.ts";
import { STAGES } from "../core/stages.ts";
import type { Stage } from "../core/stages.ts";
import { useProjectStatus } from "../features/stages/api.ts";
import type { StageState } from "../features/stages/types.ts";
import { Button, icons } from "../ui/index.ts";
import { ActionStrip } from "./ActionStrip.tsx";

const ICON: Record<Stage, icons.IconType> = { design: icons.Pencil, verify: icons.FlaskConical, synthesize: icons.Cpu, implement: icons.Layers, analyze: icons.ChartLine };

// The box behind the icon is coloured by state; the word is in the tooltip and read by screen readers.
const STATE: Record<StageState, string> = { not_run: "Not run", ok: "Passing", warn: "Warnings", fail: "Failing" };

/** The five stages in flow order, each showing the state the core reports, then the stage's actions on the right. */
export function StageBar() {
  const stage = useStage();
  const status = useProjectStatus();
  return (
    <div className="stagebar">
      <nav className="stagebar__stages" aria-label="Stages">
        {STAGES.map((s, i) => {
          const st = status.stages.find((x) => x.stage === s.id);
          const key = st?.state ?? "not_run";
          const state = STATE[key];
          const Icon = ICON[s.id];
          return (
            <button
              key={s.id}
              type="button"
              className="stage-btn"
              aria-current={stage === s.id ? "step" : undefined}
              aria-keyshortcuts={`Alt+${i + 1}`}
              title={`${s.label}: ${st?.summary ?? state}. Alt+${i + 1}`}
              onClick={() => setStage(s.id)}
            >
              <span className="stage-btn__icon" data-state={key}>
                <Icon size={16} aria-hidden="true" />
              </span>
              <span className="stage-btn__label">{s.label}</span>
              <span className="sr-only">, {state}</span>
            </button>
          );
        })}
      </nav>
      <ActionStrip />
      <Button variant="icon" label="Command palette (Ctrl+K)" onClick={() => openDialog("palette")}>
        <icons.Search size={16} aria-hidden="true" />
      </Button>
    </div>
  );
}
