import { useEffect, useId, useRef, useState } from "react";
import { Bot, ChevronDown, ChartLine, Circle, Cpu, Crosshair, FileCog, FlaskConical, Layers, MonitorCog, PenLine, Plug, ShieldCheck, SquareTerminal, Workflow } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { facts, faq, features, localAiSteps, pdks, shots, stages } from "../content.ts";
import { siteConfig } from "../site.config.ts";
import { useReducedMotion } from "../lib/theme.ts";
import type { Theme } from "../lib/theme.ts";
import { Terminal } from "./Terminal.tsx";

const ICONS: Record<string, LucideIcon> = { PenLine, FlaskConical, Cpu, Layers, LineChart: ChartLine, FileCog, MonitorCog, Crosshair, Workflow, ShieldCheck, Bot, Plug, Terminal: SquareTerminal };
const icon = (name: string): LucideIcon => ICONS[name] ?? Circle;

export function SectionHead({ eyebrow, title, lead, id }: { eyebrow: string; title: string; lead?: string; id: string }) {
  return (
    <div className="mb-10">
      <p className="eyebrow">{eyebrow}</p>
      <h2 id={id} className="h2">
        {title}
      </h2>
      {lead && <p className="lead">{lead}</p>}
    </div>
  );
}

function CountUp({ to }: { to: number }) {
  const reduced = useReducedMotion();
  const ref = useRef<HTMLSpanElement>(null);
  const [n, setN] = useState(reduced ? to : 0);
  useEffect(() => {
    if (reduced) {
      setN(to);
      return;
    }
    const el = ref.current;
    if (!el) return;
    let raf = 0;
    const io = new IntersectionObserver(([e]) => {
      if (!e.isIntersecting) return;
      io.disconnect();
      const t0 = performance.now();
      const tick = (t: number) => {
        const k = Math.min(1, (t - t0) / 1200);
        setN(Math.round(to * (1 - (1 - k) ** 3)));
        if (k < 1) raf = requestAnimationFrame(tick);
      };
      raf = requestAnimationFrame(tick);
    });
    io.observe(el);
    return () => {
      io.disconnect();
      cancelAnimationFrame(raf);
    };
  }, [to, reduced]);
  return <span ref={ref}>{n}</span>;
}

export function Facts() {
  return (
    <section aria-label="The project in numbers" className="border-y" style={{ borderColor: "var(--line)", background: "var(--surface-1)" }}>
      <dl className="wrap m-0 grid grid-cols-2 gap-6 py-8 sm:grid-cols-3 lg:grid-cols-5">
        {facts.map((f) => (
          <div key={f.label} className="flex flex-col-reverse">
            <dt className="mt-1 text-sm text-muted">{f.label}</dt>
            <dd className="m-0 font-mono text-4xl font-bold text-tealstrong">
              <CountUp to={f.value} />
            </dd>
          </div>
        ))}
      </dl>
    </section>
  );
}

export function Replay() {
  return (
    <section className="section" aria-labelledby="replay-title">
      <div className="wrap">
        <SectionHead id="replay-title" eyebrow="In the terminal" title="Real output, including the failure." lead="A shortened replay of real runs. It ends with NOT READY on purpose: a finished flow is not a ready chip." />
        <Terminal />
        <p className="mt-3 text-sm text-subtle">
          From the tutorials, run on 1 December 2026. Lines marked ... were left out; no number was changed.
        </p>
      </div>
    </section>
  );
}

export function Stages() {
  return (
    <section id="pipeline" className="section" aria-labelledby="pipeline-title" style={{ background: "var(--surface-1)" }}>
      <div className="wrap">
        <SectionHead id="pipeline-title" eyebrow="Pipeline" title="Five stages, and a gate at the end of each." lead="The app and the CLI follow the same order." />
        <ol className="m-0 grid list-none gap-4 p-0 md:grid-cols-2 lg:grid-cols-5">
          {stages.map((s) => {
            const Icon = icon(s.icon);
            return (
              <li key={s.n} className="box box-hover flex flex-col" style={{ background: "var(--surface-2)" }}>
                <div className="mb-3 flex items-center justify-between">
                  <span className="font-mono text-sm text-tealstrong">0{s.n}</span>
                  <Icon size={20} aria-hidden className="text-tealstrong" />
                </div>
                <h3 className="m-0 text-lg font-semibold">{s.name}</h3>
                <p className="mt-2 flex-1 text-sm text-muted">{s.gets}</p>
                <p className="mb-0 mt-4 border-t pt-3 text-sm" style={{ borderColor: "var(--line)" }}>
                  <span className="font-mono text-xs uppercase tracking-wider text-subtle">Gate </span>
                  {s.gate}
                </p>
              </li>
            );
          })}
        </ol>
      </div>
    </section>
  );
}

export function Features() {
  return (
    <section id="features" className="section" aria-labelledby="features-title">
      <div className="wrap">
        <SectionHead id="features-title" eyebrow="Features" title="One tool around the tools you already know." lead="It adds the glue around the open tools." />
        <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
          {features.map((f) => {
            const Icon = icon(f.icon);
            return (
              <article key={f.title} className="box box-hover">
                <Icon size={22} aria-hidden className="text-tealstrong" />
                <h3 className="mb-0 mt-3 text-base font-semibold">{f.title}</h3>
                <p className="mb-0 mt-2 text-sm text-muted">{f.body}</p>
              </article>
            );
          })}
        </div>
      </div>
    </section>
  );
}

export function LocalAi() {
  return (
    <section id="local-ai" className="section" aria-labelledby="local-ai-title" style={{ background: "var(--surface-1)" }}>
      <div className="wrap">
        <SectionHead
          id="local-ai-title"
          eyebrow="AI that runs here"
          title="A local AI model that guides you through the flow."
          lead="Set up a model on your own machine from inside the app. Your design never leaves your computer."
        />
        <ol className="m-0 grid list-none gap-4 p-0 md:grid-cols-2 lg:grid-cols-4">
          {localAiSteps.map((s, i) => (
            <li key={s.title} className="box box-hover flex flex-col" style={{ background: "var(--surface-2)" }}>
              <span className="font-mono text-sm text-tealstrong">0{i + 1}</span>
              <h3 className="mb-0 mt-3 text-lg font-semibold">{s.title}</h3>
              <p className="mb-0 mt-2 text-sm text-muted">{s.body}</p>
            </li>
          ))}
        </ol>
        <ul className="m-0 mt-8 grid list-none gap-3 p-0 text-sm text-muted md:grid-cols-3">
          <li className="box !p-4">
            <strong className="text-fg">You download it, not us.</strong> No model is bundled.
          </li>
          <li className="box !p-4">
            <strong className="text-fg">You approve every write.</strong> No shell, a fixed list of tools.
          </li>
          <li className="box !p-4">
            <strong className="text-fg">Checked by real tools.</strong> The simulator judges the result, not the model.
          </li>
        </ul>
      </div>
    </section>
  );
}

export function IndieHarness() {
  const capabilities = [
    { icon: Workflow, title: "Run trials in the background", body: "Set a run and time budget. A local worker isolates each trial and keeps running when you close Studio. Reopen the project to review progress." },
    { icon: ShieldCheck, title: "Check a trial before applying it", body: "Compare timing, power, area and verification against the baseline. Pick a trial, rerun it from a clean start, then review the proposed settings change." },
    { icon: FileCog, title: "Reuse results and project history", body: "Resume supported physical stages from validated checkpoints. Search past failures by keyword or EDA concept and compare recorded trials through MCP or the CLI." },
  ];

  return (
    <section id="indieharness" className="section" aria-labelledby="indieharness-title">
      <div className="wrap">
        <SectionHead
          id="indieharness-title"
          eyebrow="Physical optimization"
          title="IndieHarness"
          lead="Open a standard LibreLane project and choose Implement → Flow → Optimization."
        />
        <div className="grid gap-4 md:grid-cols-3">
          {capabilities.map(({ icon: Icon, title, body }) => (
            <article key={title} className="box">
              <Icon size={22} aria-hidden className="text-tealstrong" />
              <h3 className="mb-0 mt-3 text-base font-semibold">{title}</h3>
              <p className="mb-0 mt-2 text-sm text-muted">{body}</p>
            </article>
          ))}
        </div>
        <p className="mb-2 mt-6 text-sm text-muted">
          The CLI also runs trusted custom LibreLane recipes and offers RTL tracing, waveform queries and IndieBench.
        </p>
        <a href={siteConfig.links.indieharness} className="link text-sm !underline underline-offset-4">Read the IndieHarness guide</a>
      </div>
    </section>
  );
}

export function Pdks() {
  const fab = pdks.filter((p) => p.cls.startsWith("Fab"));
  const learning = pdks.filter((p) => p.cls === "Learning");
  const card = (p: (typeof pdks)[number]) => (
    <li key={p.name} className="box box-hover flex flex-col">
      <div className="flex items-baseline justify-between gap-2">
        <h4 className="m-0 font-mono text-base font-semibold">{p.name}</h4>
        <span className="font-mono text-sm text-tealstrong">{p.node}</span>
      </div>
      <p className="mb-0 mt-2 flex-1 text-sm text-muted">{p.title}</p>
      <p className="mb-0 mt-3 text-xs text-subtle">Flow: {p.flow}</p>
    </li>
  );
  return (
    <section id="pdks" className="section" aria-labelledby="pdks-title">
      <div className="wrap">
        <SectionHead
          id="pdks-title"
          eyebrow="PDKs"
          title="Eight process kits, split by what they are for."
          lead="Fab PDKs are real processes you can send to a shuttle. Learning PDKs are predictive: run the whole flow, but no tapeout."
        />
        <h3 className="mb-3 text-sm font-semibold uppercase tracking-wider text-subtle">Fab PDKs: real processes</h3>
        <ul className="m-0 grid list-none gap-4 p-0 sm:grid-cols-2 lg:grid-cols-4">{fab.map(card)}</ul>
        <h3 className="mb-3 mt-10 text-sm font-semibold uppercase tracking-wider text-subtle">Learning PDKs: predictive, not manufacturable</h3>
        <ul className="m-0 grid list-none gap-4 p-0 sm:grid-cols-2 lg:grid-cols-4">{learning.map(card)}</ul>
        <p className="mt-6 text-sm text-muted">A chip is ready only when signoff is clean and the shuttle precheck has passed.</p>
      </div>
    </section>
  );
}

export function Gallery({ theme }: { theme: Theme }) {
  const uid = useId();
  const [i, setI] = useState(0);
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const onKey = (e: React.KeyboardEvent) => {
    const k = { ArrowRight: 1, ArrowLeft: -1 }[e.key as "ArrowRight" | "ArrowLeft"];
    if (e.key === "Home" || e.key === "End" || k) {
      e.preventDefault();
      const n = e.key === "Home" ? 0 : e.key === "End" ? shots.length - 1 : (i + (k ?? 0) + shots.length) % shots.length;
      setI(n);
      refs.current[n]?.focus();
    }
  };
  const s = shots[i];
  return (
    <section id="gallery" className="section" aria-labelledby="gallery-title" style={{ background: "var(--surface-1)" }}>
      <div className="wrap">
        <SectionHead id="gallery-title" eyebrow="The app" title="A workspace built around the pipeline." lead="The running desktop app with a real project." />
        <div role="tablist" aria-label="App screenshots" className="mb-4 flex flex-wrap gap-2" onKeyDown={onKey}>
          {shots.map((x, n) => (
            <button
              key={x.id}
              ref={(el) => {
                refs.current[n] = el;
              }}
              role="tab"
              type="button"
              id={`${uid}-tab-${x.id}`}
              aria-selected={n === i}
              aria-controls={`${uid}-panel`}
              tabIndex={n === i ? 0 : -1}
              onClick={() => setI(n)}
              className="btn !min-h-10"
              style={n === i ? { background: "var(--teal-bg)", borderColor: "var(--teal)" } : undefined}
            >
              {x.label}
            </button>
          ))}
        </div>
        <div role="tabpanel" id={`${uid}-panel`} aria-labelledby={`${uid}-tab-${s.id}`} className="box !p-0 overflow-hidden">
          <img src={`./assets/${s.file}-${theme}.webp`} width={1440} height={900} alt={s.alt} loading="lazy" className="block h-auto w-full" />
        </div>
        <p className="mt-3 text-sm text-muted">{s.caption}</p>
      </div>
    </section>
  );
}

export function Open() {
  return (
    <section id="open" className="section" aria-labelledby="open-title">
      <div className="wrap grid gap-8 lg:grid-cols-2">
        <div>
          <p className="eyebrow">Free and open</p>
          <h2 id="open-title" className="h2">
            Apache-2.0. Everything the CLI does is free.
          </h2>
          <p className="lead">No price list, no account. Read the code, run it offline, change it.</p>
        </div>
        <div className="box">
          <h3 className="m-0 text-base font-semibold">What it cannot do</h3>
          <ul className="mb-0 mt-3 list-disc space-y-2 pl-5 text-sm text-muted">
            <li>Open PDKs are 130 nm and 180 nm class. This is not a path to advanced nodes.</li>
            <li>No UVM and no full SVA support.</li>
            <li>Linux and macOS are less tested than Windows.</li>
            <li>Small local AI models make many mistakes when they write RTL. Read what you approve.</li>
          </ul>
        </div>
      </div>
    </section>
  );
}

export function Faq({ tapeoutProven }: { tapeoutProven: boolean }) {
  const uid = useId();
  const [open, setOpen] = useState<number | null>(0);
  return (
    <section id="faq" className="section" aria-labelledby="faq-title" style={{ background: "var(--surface-1)" }}>
      <div className="wrap max-w-3xl">
        <SectionHead id="faq-title" eyebrow="FAQ" title="Questions people ask first." />
        <div className="space-y-3">
          {faq.map((f, n) => (
            <div key={f.q} className="box !p-0">
              <h3 className="m-0">
                <button
                  type="button"
                  className="flex w-full items-center justify-between gap-4 rounded-xl px-5 py-4 text-left text-base font-semibold"
                  aria-expanded={open === n}
                  aria-controls={`${uid}-a${n}`}
                  id={`${uid}-q${n}`}
                  onClick={() => setOpen(open === n ? null : n)}
                >
                  {f.q}
                  <ChevronDown size={18} aria-hidden className={open === n ? "rotate-180" : ""} />
                </button>
              </h3>
              <div id={`${uid}-a${n}`} role="region" aria-labelledby={`${uid}-q${n}`} hidden={open !== n} className="px-5 pb-4 text-sm text-muted">
                <p className="m-0">{f.a}</p>
                {tapeoutProven && f.q.startsWith("Which PDKs") && <p className="mb-0 mt-3">The project owner has taped out a chip made with IndieSilicon; see the repository for the build story.</p>}
              </div>
            </div>
          ))}
        </div>
      </div>
    </section>
  );
}
