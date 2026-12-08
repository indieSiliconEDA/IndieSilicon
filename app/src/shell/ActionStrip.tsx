import { useStage } from "../core/layout.ts";
import { useContributions } from "../core/registry.ts";
import type { ToolbarAction } from "../core/registry.ts";
import { inStage } from "../core/stages.ts";
import { useProjectStatus } from "../features/stages/api.ts";
import { Button } from "../ui/index.ts";

function ActionButton({ action }: { action: ToolbarAction }) {
  // `useStatus` is a hook supplied by the feature; the action list is stable per
  // registration, so the hook order is stable too.
  const status = action.useStatus?.() ?? { enabled: true };
  if (status.hidden) return null;
  return (
    <Button variant={action.primary ? "primary" : "secondary"} className="action-btn" data-active={status.active ? "true" : undefined} title={action.title ?? action.label} disabled={!status.enabled} onClick={() => void action.run()}>
      {action.icon}
      <span className="action-btn__label">{action.label}</span>
    </Button>
  );
}

/** The current stage's summary, then its actions on the right of the stage row. */
export function ActionStrip() {
  const stage = useStage();
  const actions = useContributions("toolbar").filter((a) => inStage(a, stage));
  const summary = useProjectStatus().stages.find((s) => s.stage === stage)?.summary;
  return (
    <div className="actionstrip" role="toolbar" aria-label="Stage actions">
      {summary && <span className="actionstrip__summary">{summary}</span>}
      {actions.map((a, i) => (
        <span key={a.id} className={`actionstrip__item${i > 0 && actions[i - 1]?.group !== a.group ? " actionstrip__item--sep" : ""}`}>
          {a.control ? <a.control /> : <ActionButton action={a} />}
        </span>
      ))}
    </div>
  );
}
