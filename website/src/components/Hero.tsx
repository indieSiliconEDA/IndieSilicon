import { useEffect, useState } from "react";
import { Check, Copy, Download, Code } from "lucide-react";
import { siteConfig } from "../site.config.ts";
import { githubUrl } from "../lib/downloads.ts";
import { useReducedMotion } from "../lib/theme.ts";
import type { Theme } from "../lib/theme.ts";
import { Mark } from "./Logo.tsx";
import { ext } from "./Nav.tsx";

const VERBS = ["Lint.", "Simulate.", "Prove.", "Synthesize.", "Place.", "Route.", "Sign off."];
const QUICK = "indie new my_counter\ncd my_counter\nindie sim";

export function CopyButton({ text, label }: { text: string; label: string }) {
  const [done, setDone] = useState(false);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      setDone(true);
      setTimeout(() => setDone(false), 1800);
    } catch {
      /* clipboard blocked: the text stays selectable */
    }
  };
  return (
    <button type="button" onClick={copy} className="inline-flex h-8 items-center gap-1 rounded-md border px-2 text-xs text-muted hover:text-fg" style={{ borderColor: "var(--line-strong)" }} aria-label={done ? "Copied" : label}>
      {done ? <Check size={14} aria-hidden /> : <Copy size={14} aria-hidden />}
      <span aria-live="polite">{done ? "Copied" : "Copy"}</span>
    </button>
  );
}

/** Cycles through the stage verbs; static (all verbs, no animation) under prefers-reduced-motion. */
function Verbs() {
  const reduced = useReducedMotion();
  const [i, setI] = useState(0);
  useEffect(() => {
    if (reduced) return;
    const t = setInterval(() => setI((n) => (n + 1) % VERBS.length), 1600);
    return () => clearInterval(t);
  }, [reduced]);
  if (reduced) return <p className="mt-3 font-mono text-lg text-tealstrong">{VERBS.join(" ")}</p>;
  return (
    <p className="mt-3 font-mono text-lg text-tealstrong" aria-hidden>
      {VERBS[i]}
      <span className="caret" />
    </p>
  );
}

export function Hero({ theme }: { theme: Theme }) {
  const gh = githubUrl(siteConfig.repo);
  return (
    <section id="top" className="relative overflow-hidden" aria-labelledby="hero-title">
      <div className="page-glow pointer-events-none absolute inset-0" aria-hidden />
      <div className="grid-fade pointer-events-none absolute inset-0" aria-hidden />
      <div className="lights pointer-events-none absolute inset-x-0 bottom-0 h-[34rem]" aria-hidden>
        {Array.from({ length: 12 }, (_, i) => (
          <i key={i} />
        ))}
      </div>
      <div className="wrap relative grid items-center gap-10 pb-16 pt-14 lg:grid-cols-[1.05fr_1fr] lg:pb-24 lg:pt-20">
        <div>
          <div className="mb-4 flex items-center gap-4">
            <Mark size={120} animate />
            <p className="eyebrow !mb-0">
              v{siteConfig.version}
            </p>
          </div>
          <h1 id="hero-title" className="text-4xl font-bold leading-tight tracking-tight sm:text-5xl lg:text-6xl">
            Chip design for everyone.
          </h1>
          <Verbs />
          <p className="lead">
            Anyone who wants to design a chip can start here, with no licence, no account and no chip-design background. You write Verilog and IndieSilicon takes it from RTL to a GDS layout with Yosys, Verilator, OpenROAD, KLayout and the other open EDA tools, from one project file, a desktop app or the CLI. An AI model, local or cloud and opt-in, can be set up inside the app to guide you through each step, and it only gets a list of allowed tools and needs your approval for every file write. Eight PDKs are included, from sky130 to learning-only 2 nm kits.
          </p>
          <div className="mt-8 flex flex-wrap gap-3">
            <a href="#download" className="btn btn-primary">
              <Download size={18} aria-hidden /> Download
            </a>
            {gh ? (
              <a href={gh} className="btn" {...ext}>
                <Code size={18} aria-hidden /> View on GitHub<span className="sr-only"> (opens in a new tab)</span>
              </a>
            ) : (
              <span className="btn" aria-disabled="true">
                <Code size={18} aria-hidden /> Repository not public yet
              </span>
            )}
          </div>
          <div className="box mt-8 max-w-md !p-0 overflow-hidden">
            <div className="flex items-center justify-between border-b px-3 py-1.5" style={{ borderColor: "var(--line)" }}>
              <span className="font-mono text-xs text-subtle">quick start (once indie is installed)</span>
              <CopyButton text={QUICK} label="Copy the quick start commands" />
            </div>
            <pre tabIndex={0} className="m-0 overflow-x-auto px-3 py-3 font-mono text-[13px] leading-6">
              <code>
                <span className="text-subtle">$ </span>indie new my_counter{"\n"}
                <span className="text-subtle">$ </span>cd my_counter{"\n"}
                <span className="text-subtle">$ </span>indie sim
              </code>
            </pre>
          </div>
        </div>
        <div className="relative">
          <div className="box !p-0 overflow-hidden shadow-2xl" style={{ boxShadow: "0 24px 60px -24px var(--glow)" }}>
            <div className="flex items-center gap-1.5 border-b px-3 py-2" style={{ borderColor: "var(--line)", background: "var(--surface-2)" }} aria-hidden>
              <span className="h-2.5 w-2.5 rounded-full" style={{ background: "var(--line-strong)" }} />
              <span className="h-2.5 w-2.5 rounded-full" style={{ background: "var(--line-strong)" }} />
              <span className="h-2.5 w-2.5 rounded-full" style={{ background: "var(--line-strong)" }} />
              <span className="ml-3 font-mono text-xs text-subtle">IndieSilicon Studio</span>
            </div>
            <img
              src={`./assets/signoff-${theme}.webp`}
              width={1360}
              height={860}
              alt="The IndieSilicon desktop app on the Analyze stage: a signoff dashboard with timing, DRC, LVS, antenna, slew and power cards, and a banner reading Predictive PDK, not manufacturable."
              className="block h-auto w-full"
            />
          </div>
        </div>
      </div>
    </section>
  );
}
