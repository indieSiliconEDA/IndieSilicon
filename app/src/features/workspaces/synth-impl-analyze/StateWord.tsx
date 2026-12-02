// A step or check state as an icon shape plus a word (never colour alone).

import type { StepState } from "../../flow/types.ts";
import { icons } from "../../../ui/index.ts";
import type { CheckStatus } from "../../signoff/types.ts";

const STEP_ICON: Record<StepState, icons.IconType> = {
  pending: icons.Circle,
  running: icons.LoaderCircle,
  ok: icons.CircleCheck,
  warn: icons.CircleAlert,
  fail: icons.CircleX,
  skipped: icons.CircleSlash,
};
/** The words of the flow graph (`STATE_LABEL` in flow/model.ts), so the two views agree. */
export function StepStateWord({ state, text }: { state: StepState; text: string }) {
  const Icon = STEP_ICON[state];
  return (
    <span className="ws-state" data-state={state}>
      <Icon size={14} aria-hidden="true" />
      {text}
    </span>
  );
}

const CHECK: Record<CheckStatus, { state: string; text: string; Icon: icons.IconType }> = {
  pass: { state: "ok", text: "Pass", Icon: icons.CircleCheck },
  fail: { state: "fail", text: "Fail", Icon: icons.CircleX },
  not_run: { state: "pending", text: "Not run", Icon: icons.Circle },
};
export function CheckStateWord({ status }: { status: CheckStatus }) {
  const { state, text, Icon } = CHECK[status];
  return (
    <span className="ws-state" data-state={state}>
      <Icon size={14} aria-hidden="true" />
      {text}
    </span>
  );
}
