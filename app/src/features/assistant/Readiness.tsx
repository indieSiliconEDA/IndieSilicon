// Before a run: which Autopilot steps will run and what the others need (a PDK, a clock, a
// testbench). Core decides (`indie build --check`); this only shows it, one short line per step.

import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";

import { setStage } from "../../core/layout.ts";
import { StatusPill, icons } from "../../ui/index.ts";
import type { Status } from "../../ui/index.ts";
import { STEP_LABEL } from "./run.ts";
import type { Step } from "./types.ts";

export interface StepReadiness {
  step: Step;
  state: "ready" | "needs" | "skipped";
  note: string | null;
}

const STEPS: readonly Step[] = ["lint", "sim", "formal", "synth", "flow", "signoff"];
const STATES = ["ready", "needs", "skipped"] as const;

export function parseReadiness(v: unknown): StepReadiness[] {
  if (!Array.isArray(v)) throw new Error("autopilot_readiness: expected a list");
  return v.map((r: Record<string, unknown>) => {
    if (!STEPS.includes(r["step"] as Step) || !STATES.includes(r["state"] as StepReadiness["state"])) throw new Error("autopilot_readiness: unknown step or state");
    return { step: r["step"] as Step, state: r["state"] as StepReadiness["state"], note: typeof r["note"] === "string" ? r["note"] : null };
  });
}

let fetcher = async (root: string, writesDesign: boolean): Promise<StepReadiness[]> => parseReadiness(await invoke("autopilot_readiness", { root, writesDesign }));

/** Test hook. */
export function setReadinessFetcher(f: typeof fetcher): void {
  fetcher = f;
}

const LOOK: Record<StepReadiness["state"], { Icon: typeof icons.Circle; tone: Status; word: string }> = {
  ready: { Icon: icons.CircleCheck, tone: "ok", word: "ready" },
  needs: { Icon: icons.CircleAlert, tone: "warn", word: "needs setup" },
  skipped: { Icon: icons.SkipForward, tone: "neutral", word: "skipped" },
};

/** `refreshKey`: anything that changes when the project file does (the steps are read again). */
export function Readiness({ root, writesDesign, refreshKey }: { root: string; writesDesign: boolean; refreshKey: unknown }) {
  const [steps, setSteps] = useState<StepReadiness[] | null>(null);
  useEffect(() => {
    let live = true;
    fetcher(root, writesDesign).then(
      (s) => live && setSteps(s),
      () => live && setSteps(null), // unknown: show nothing rather than a guess
    );
    return () => {
      live = false;
    };
  }, [root, writesDesign, refreshKey]);
  if (!steps) return null;
  return (
    <ol className="asst-steps asst-ready" aria-label="Which steps will run">
      {steps.map((s) => {
        const { Icon, tone, word } = LOOK[s.state];
        // Flow and signoff are set up on the Implement stage (PDK list, Clock box).
        const toImplement = s.state === "needs" && (s.step === "flow" || s.step === "signoff");
        return (
          <li key={s.step} className={`asst-step asst-step--${s.state}`}>
            <Icon size={16} aria-hidden="true" />
            <span className="asst-step__name">{STEP_LABEL[s.step]}</span>
            <StatusPill status={tone}>{word}</StatusPill>
            {s.note &&
              (toImplement ? (
                <button type="button" className="asst-step__sum asst-ready__link" onClick={() => setStage("implement")}>
                  {s.note}
                </button>
              ) : (
                <span className="asst-step__sum">{s.note}</span>
              ))}
          </li>
        );
      })}
    </ol>
  );
}
