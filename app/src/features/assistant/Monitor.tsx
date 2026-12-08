// The Monitor tab: what the autopilot's model writes and which tools it calls, live, between the
// pipeline steps. Read-only; the Autopilot tab still holds the approvals and the Stop button.

import { useEffect, useRef } from "react";

import { StatusPill, icons } from "../../ui/index.ts";
import type { Status } from "../../ui/index.ts";
import { Markdown } from "../agent/markdown.tsx";
import { ToolCard } from "../agent/ToolCard.tsx";
import { useRun } from "./api.ts";
import { STEP_LABEL, STEP_WORD } from "./run.ts";
import type { LiveEntry, StepState } from "./run.ts";

const TONE: Record<StepState, Status> = { pending: "neutral", running: "info", ok: "ok", failed: "error", skipped: "neutral" };

/** A proposed file as code, not as escaped JSON. */
function Proposal({ input, output, isError }: { input: unknown; output: string | null; isError: boolean }) {
  const o = input !== null && typeof input === "object" ? (input as Record<string, unknown>) : {};
  const text = (k: string) => (typeof o[k] === "string" ? (o[k] as string) : "");
  return (
    <div className="asst-live__file">
      <div className="asst-live__path">
        <icons.FileText size={14} aria-hidden="true" /> Proposed <span className="asst-mono">{text("path") || "a file"}</span>
      </div>
      {text("rationale") && <p className="asst-muted">{text("rationale")}</p>}
      <pre className="asst-live__code">{text("new_content")}</pre>
      {isError && output && <p className="asst-live__err">{output}</p>}
    </div>
  );
}

function Entry({ e }: { e: LiveEntry }) {
  switch (e.kind) {
    case "round":
      return (
        <h3 className="asst-live__round">
          <icons.Bot size={14} aria-hidden="true" /> {e.title}
        </h3>
      );
    case "step":
      return (
        <div className="asst-live__step">
          <span className="asst-step__name">{STEP_LABEL[e.step]}</span>
          <StatusPill status={TONE[e.state]}>{STEP_WORD[e.state]}</StatusPill>
          {e.summary && <span className="asst-muted">{e.summary}</span>}
        </div>
      );
    case "text":
      return <Markdown text={e.text} />;
    case "tool":
      return e.name === "propose_edit" ? (
        <Proposal input={e.input} output={e.output} isError={e.isError} />
      ) : (
        <ToolCard tool={{ kind: "tool", id: e.id, name: e.name, input: e.input, status: e.output === null ? "running" : e.isError ? "error" : "ok", startedMs: 0, ...(e.output === null ? {} : { output: e.output }) }} />
      );
    case "note":
      return <p className="asst-muted asst-live__note">{e.text}</p>;
  }
}

export function MonitorTab() {
  const live = useRun((s) => s.live);
  const asking = useRun((s) => s.asking);
  const phase = useRun((s) => s.phase);
  const model = useRun((s) => s.model);
  const box = useRef<HTMLDivElement>(null);
  // Follow new output while the view is at the bottom; leave it alone after the person scrolls up.
  const follow = useRef(true);
  useEffect(() => {
    const el = box.current;
    if (el && follow.current) el.scrollTop = el.scrollHeight;
  }, [live, asking]);
  const waitingFirst = asking !== null && live.at(-1)?.kind === "round";
  return (
    <div className="pv pf asst-live" data-testid="autopilot-monitor">
      <div className="pv__head">
        <h2 className="pv__title">Autopilot monitor</h2>
        {model && <span className="asst-muted asst-mono">{model}</span>}
      </div>
      <div
        className="asst-live__body"
        ref={box}
        onScroll={(ev) => {
          const el = ev.currentTarget;
          follow.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
        }}
      >
        {phase === "idle" && <p className="asst-muted">No run yet. Start one in the Autopilot tab; what the model does shows here as it happens.</p>}
        {live.map((e, i) => (
          <Entry key={i} e={e} />
        ))}
        {asking && (
          <p className="asst-muted" role="status">
            <icons.LoaderCircle size={14} aria-hidden="true" className="asst-spin" /> {waitingFirst ? "Waiting for the model's first words..." : "The model is working..."}
          </p>
        )}
      </div>
    </div>
  );
}
