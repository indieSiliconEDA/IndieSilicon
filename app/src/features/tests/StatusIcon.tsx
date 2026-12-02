import { icons } from "../../ui/index.ts";
import { phaseWord } from "./phase.ts";
import type { Phase } from "./types.ts";

const ICON = {
  idle: icons.CircleDashed,
  queued: icons.Clock,
  running: icons.LoaderCircle,
  pass: icons.CircleCheck,
  fail: icons.CircleX,
  error: icons.CircleAlert,
  skip: icons.CircleSlash,
} as const;

/** The status mark of one test. It has an accessible label, so tests and screen readers can read it. */
export function StatusIcon({ phase, size = 14 }: { phase: Phase; size?: number }) {
  const Icon = ICON[phase];
  const label = phaseWord(phase);
  return (
    <span className={`tests-status tests-status--${phase}`} role="img" aria-label={label} title={label}>
      <Icon size={size} strokeWidth={2.25} aria-hidden="true" />
    </span>
  );
}
