// The state of a step as a shape (and the caller adds the word), so it never rests on colour alone.

import { icons } from "../../ui/index.ts";
import type { StepState } from "./types.ts";

export function StateIcon({ state, size = 14 }: { state: StepState; size?: number }) {
  switch (state) {
    case "ok":
      return <icons.CircleCheck size={size} aria-hidden="true" />;
    case "warn":
      return <icons.TriangleAlert size={size} aria-hidden="true" />;
    case "fail":
      return <icons.CircleX size={size} aria-hidden="true" />;
    case "running":
      return <icons.LoaderCircle size={size} className="vw-spin" aria-hidden="true" />;
    case "skipped":
      return <icons.CircleSlash size={size} aria-hidden="true" />;
    default:
      return <icons.Circle size={size} aria-hidden="true" />;
  }
}
