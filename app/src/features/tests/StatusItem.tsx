import { showActivity } from "../../core/layout.ts";
import { icons } from "../../ui/index.ts";
import { StatusButton } from "../panel/StatusButton.tsx";
import type { Tone } from "../panel/StatusButton.tsx";
import { summarize, useTests } from "./api.ts";

/** Status bar summary of the explorer: `tests 3/3`, `tests 1 failed`, `tests running...`. Click opens it. */
export function TestsStatus() {
  const { entries, running } = useTests((s) => ({ entries: s.entries, running: s.run !== null }));
  if (entries.length === 0 && !running) return null;
  const s = summarize(entries);
  const ran = s.passed + s.failed;
  let text: string;
  let tone: Tone;
  let Icon = icons.FlaskConical;
  if (running) {
    text = "tests running...";
    tone = "warn";
    Icon = icons.LoaderCircle;
  } else if (s.failed > 0) {
    text = `tests ${s.failed} failed`;
    tone = "error";
    Icon = icons.CircleX;
  } else if (ran > 0) {
    text = `tests ${s.passed}/${s.total - s.skipped} passed`;
    tone = "ok";
    Icon = icons.CircleCheck;
  } else {
    text = `tests ${s.total}`;
    tone = "muted";
  }
  return (
    <StatusButton tone={tone} icon={<Icon size={12} aria-hidden="true" />} title="Show the Test Explorer" onClick={() => showActivity("left", "tests")}>
      {text}
    </StatusButton>
  );
}
