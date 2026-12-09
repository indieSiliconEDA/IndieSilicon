import { useEffect, useRef, useState } from "react";
import { tools } from "../content.ts";
import { useReducedMotion } from "../lib/theme.ts";
import { Mark } from "./Logo.tsx";

const SHORT: Record<string, string> = { "Icarus Verilog": "Icarus", "OpenROAD-flow-scripts": "ORFS" };
const smooth = (x: number) => {
  const t = Math.min(1, Math.max(0, x));
  return t * t * (3 - 2 * t);
};

/** How far the tools have merged into the logo (0 spread out, 1 merged) for scroll progress `p` of the pinned section. */
export const mergeOf = (p: number) => smooth((p - 0.15) / 0.7);

/** Where tool `i` of `n` sits, in % of the square, when the merge is `e`. Alternate rings keep the labels apart. */
export function toolPos(i: number, n: number, e: number) {
  const a = -Math.PI / 2 + (i * 2 * Math.PI) / n;
  const r = (i % 2 ? 29 : 42) * (1 - e);
  // a tool fades out as it crosses the rim of the logo disc (radius 17)
  return { x: 50 + r * Math.cos(a), y: 50 + r * Math.sin(a), shown: smooth((r - 15) / 8) };
}

/** The open tools around the IndieSilicon mark; scrolling through the pinned section pulls them into it. Static under reduced motion. */
export function ToolOrbit() {
  const reduced = useReducedMotion();
  const ref = useRef<HTMLElement>(null);
  const [p, setP] = useState(0);
  useEffect(() => {
    if (reduced) return;
    let raf = 0;
    const update = () => {
      raf = 0;
      const el = ref.current;
      if (!el) return;
      const r = el.getBoundingClientRect();
      const span = r.height - window.innerHeight;
      setP(span > 0 ? Math.min(1, Math.max(0, -r.top / span)) : 0);
    };
    const onScroll = () => {
      if (!raf) raf = requestAnimationFrame(update);
    };
    update();
    window.addEventListener("scroll", onScroll, { passive: true });
    window.addEventListener("resize", onScroll);
    return () => {
      window.removeEventListener("scroll", onScroll);
      window.removeEventListener("resize", onScroll);
      cancelAnimationFrame(raf);
    };
  }, [reduced]);
  const e = reduced ? 0 : mergeOf(p);
  const n = tools.length;
  return (
    <section id="tools" ref={ref} aria-labelledby="tools-title" style={reduced ? undefined : { height: "240vh" }}>
      <div className={reduced ? "section" : "sticky top-0 flex h-screen flex-col justify-center overflow-hidden pt-16"}>
        <div className="wrap text-center">
          <p className="eyebrow">Under the hood</p>
          <h2 id="tools-title" className="h2">
            {n} open tools. One app.
          </h2>
        </div>
        <div
          role="img"
          aria-label={`The IndieSilicon logo in the centre, linked to the open tools it drives: ${tools.join(", ")}.`}
          className="relative mx-auto mt-4"
          style={{ width: "min(90vw, 66vh, 620px)", aspectRatio: "1" }}
        >
          <svg viewBox="0 0 100 100" className="absolute inset-0 h-full w-full" aria-hidden>
            {tools.map((t, i) => {
              const { x, y, shown } = toolPos(i, n, e);
              return <line key={t} className="orbit-flow" x1={x} y1={y} x2={50} y2={50} stroke="var(--teal)" strokeOpacity={0.45 * shown} strokeWidth={1.2} vectorEffect="non-scaling-stroke" />;
            })}
          </svg>
          <div
            className="absolute left-1/2 top-1/2 grid place-items-center rounded-full border"
            aria-hidden
            style={{
              width: "34%",
              aspectRatio: "1",
              transform: `translate(-50%, -50%) scale(${1 + 0.18 * e})`,
              borderColor: "var(--teal)",
              background: "var(--surface-1)",
              boxShadow: `0 0 ${20 + 50 * e}px ${4 + 10 * e}px var(--glow)`,
            }}
          >
            <Mark size={120} />
          </div>
          {tools.map((t, i) => {
            const { x, y, shown } = toolPos(i, n, e);
            return (
              <span
                key={t}
                aria-hidden
                className="chip absolute whitespace-nowrap !text-[11px] sm:!text-sm"
                style={{ left: `${x}%`, top: `${y}%`, transform: `translate(-50%, -50%) scale(${1 - 0.4 * e})`, opacity: shown, visibility: shown > 0 ? undefined : "hidden", background: "var(--surface-2)" }}
              >
                {SHORT[t] ? (
                  <>
                    <span className="sm:hidden">{SHORT[t]}</span>
                    <span className="hidden sm:inline">{t}</span>
                  </>
                ) : (
                  t
                )}
              </span>
            );
          })}
        </div>
        <p className="wrap mt-4 text-center text-muted">IndieSilicon wraps them; it reimplements none.</p>
      </div>
    </section>
  );
}
