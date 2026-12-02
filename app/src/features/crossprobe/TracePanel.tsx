import { useState } from "react";

import { Button, EmptyState, icons } from "../../ui/index.ts";
import { useProjectRoot } from "../project/api.ts";
import { ensureIndex, useIndexState } from "./session.ts";
import { answerChoice, openAt, openLink, showSignal, traceBack, useTrace } from "./trace.ts";
import type { Focus } from "./trace.ts";
import type { Link, SignalHit } from "./types.ts";
import { addPathsToWaveform } from "./waveform.ts";

import "../viewer-chrome.css";

const KIND_LABEL: Record<string, string> = {
  assign: "assign",
  blocking: "blocking =",
  nonblocking: "nonblocking <=",
  initializer: "initializer",
  condition: "condition",
  port: "port connection",
};

function Choice() {
  const { choice } = useTrace();
  const [picked, setPicked] = useState<Set<string>>(new Set());
  if (!choice) return null;
  const toggle = (path: string) =>
    setPicked((s) => {
      const next = new Set(s);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  const chosen = (hits: SignalHit[]) => {
    setPicked(new Set());
    answerChoice(hits);
  };
  const multi = choice.purpose === "waveform";
  return (
    <div className="xp__choice" role="group" aria-label="Choose an instance">
      <div className="xp__choice-title">{choice.title}</div>
      {choice.hits.map((h) => (
        <div key={h.path} className="xp__choice-row">
          {multi && <input type="checkbox" className="vw-check" checked={picked.has(h.path)} onChange={() => toggle(h.path)} aria-label={h.path} />}
          <button type="button" className="xp__path" onClick={() => (multi ? toggle(h.path) : chosen([h]))} title={`Declared at ${h.decl.file}:${h.decl.line}`}>
            {h.path}
          </button>
          <span className="vw-dim">
            {h.module} {h.decl.file}:{h.decl.line}
          </span>
        </div>
      ))}
      <div className="xp__choice-actions">
        {multi && (
          <>
            <Button variant="primary" onClick={() => chosen(choice.hits.filter((h) => picked.has(h.path)))} disabled={picked.size === 0}>
              Add selected
            </Button>
            <Button onClick={() => chosen(choice.hits)}>Add all</Button>
          </>
        )}
        <Button variant="ghost" onClick={() => chosen([])}>
          Cancel
        </Button>
      </div>
    </div>
  );
}

function LinkRow({ link, focus }: { link: Link; focus: Focus }) {
  const what = KIND_LABEL[link.kind] ?? link.kind;
  return (
    <div className="xp__row" role="listitem">
      <button type="button" className="xp__where" onClick={() => void openLink(link)} title="Open in editor">
        {link.at.file}:{link.at.line}
      </button>
      <span className="xp__kind">
        {what}
        {link.scope ? ` in ${link.scope}` : ""}
      </span>
      <code className="xp__text">{link.text ?? ""}</code>
      <span className="xp__chips">
        {link.via && (
          <button type="button" className="xp__chip" onClick={() => void showSignal(link.via!, focus)} title="Follow this signal">
            via {link.via}
          </button>
        )}
        {link.related
          .filter((r) => r !== link.via)
          .map((r) => (
            <button key={r} type="button" className="xp__chip" onClick={() => void showSignal(r, focus)} title="Follow this signal">
              {r}
            </button>
          ))}
      </span>
    </div>
  );
}

function Section({ title, links, empty, focus }: { title: string; links: Link[]; empty: string; focus: Focus }) {
  return (
    <section className="xp__section" aria-label={title}>
      <h4 className="xp__h">
        {title} <span className="vw-dim">({links.length})</span>
      </h4>
      {links.length === 0 ? <div className="xp__none">{empty}</div> : <div role="list">{links.map((l, i) => <LinkRow key={`${l.at.file}:${l.at.line}:${l.at.column}:${i}`} link={l} focus={focus} />)}</div>}
    </section>
  );
}

export function TracePanel() {
  const t = useTrace();
  const idx = useIndexState();
  const root = useProjectRoot();
  const c = t.connections;

  const phaseIcon =
    idx.phase === "building" ? (
      <icons.LoaderCircle size={14} className="vw-spin" aria-hidden="true" />
    ) : idx.phase === "ready" ? (
      <icons.CircleCheck size={14} aria-hidden="true" />
    ) : idx.phase === "failed" ? (
      <icons.CircleX size={14} aria-hidden="true" />
    ) : idx.phase === "unavailable" ? (
      <icons.TriangleAlert size={14} aria-hidden="true" />
    ) : (
      <icons.Info size={14} aria-hidden="true" />
    );

  return (
    <div className="xp ui-scope">
      <div className="xp__tools">
        <span className={`xp__status xp__status--${idx.phase}`} title={idx.message ?? undefined}>
          {phaseIcon}
          <span>
            {idx.phase === "building" && "Elaborating the design..."}
            {idx.phase === "ready" && idx.status && `${idx.status.instances} instance(s), ${idx.status.signals} signal(s) under ${idx.status.tops.join(", ")}${idx.status.stale ? " (sources changed)" : ""}`}
            {idx.phase === "failed" && `Elaboration failed: ${idx.message ?? ""}`}
            {idx.phase === "unavailable" && `Unavailable: ${idx.message ?? ""}`}
            {idx.phase === "idle" && "Not elaborated yet. Right-click a signal in the editor: Show drivers."}
          </span>
        </span>
        {idx.phase === "ready" && idx.message && <span className="xp__warn">{idx.message}</span>}
        <Button variant="ghost" onClick={() => void traceBack()} disabled={t.history.length === 0}>
          <icons.ArrowLeft size={14} aria-hidden="true" />
          Back
        </Button>
        <Button variant="ghost" onClick={() => void ensureIndex({ force: true })} disabled={!root || idx.phase === "building"}>
          <icons.RefreshCw size={14} aria-hidden="true" />
          Rebuild
        </Button>
      </div>
      <Choice />
      {t.error && (
        <div className="xp__error" role="alert">
          <icons.CircleAlert size={14} aria-hidden="true" />
          <span>{t.error}</span>
        </div>
      )}
      {!c && !t.error && !t.choice && !t.loading && (
        <EmptyState
          icon={<icons.Waypoints size={24} />}
          title="No signal traced yet"
          hint="Right-click a signal in a Verilog file and choose Show drivers or Show loads."
          action={
            root && (idx.phase === "idle" || idx.phase === "failed") ? (
              <Button variant="primary" onClick={() => void ensureIndex({ force: true })}>
                Elaborate the design
              </Button>
            ) : undefined
          }
        />
      )}
      {t.loading && !c && (
        <div className="xp__none" role="status">
          <icons.LoaderCircle size={14} className="vw-spin" aria-hidden="true" /> Tracing...
        </div>
      )}
      {c && (
        <div className="xp__body">
          <div className="xp__head">
            <span className="xp__path xp__path--static">{c.signal.path}</span>
            <span className="vw-dim">
              {c.signal.direction ? `${c.signal.direction} ` : ""}
              {c.signal.kind} {c.signal.type}
            </span>
            <button type="button" className="vw-link" onClick={() => void openAt(c.signal.decl)}>
              Declaration {c.signal.decl.file}:{c.signal.decl.line}
            </button>
            <Button onClick={() => void addPathsToWaveform([c.signal.path])}>
              <icons.AudioWaveform size={14} aria-hidden="true" />
              Add to waveform
            </Button>
          </div>
          <div className="ui-tabs__list xp__tabs" role="tablist" aria-label="Drivers or loads">
            {(["drivers", "loads"] as const).map((f) => (
              <button
                key={f}
                type="button"
                role="tab"
                aria-selected={t.focus === f}
                className="ui-tabs__tab"
                onClick={() => void showSignal(c.signal.path, f, { push: false })}
              >
                {f === "drivers" ? `Drivers (${c.drivers.length})` : `Loads (${c.loads.length})`}
              </button>
            ))}
          </div>
          {t.focus === "drivers" ? (
            <Section title="Drivers" links={c.drivers} empty="Nothing in the design drives this signal (a top-level input, or never assigned)." focus={t.focus} />
          ) : (
            <Section title="Loads" links={c.loads} empty="Nothing in the design reads this signal." focus={t.focus} />
          )}
        </div>
      )}
    </div>
  );
}
