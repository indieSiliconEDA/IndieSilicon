import { useEffect, useRef, useState } from "react";
import { RotateCcw } from "lucide-react";
import { terminalScript, type Line } from "../content.ts";
import { useReducedMotion } from "../lib/theme.ts";

const fullText = terminalScript.map((l) => l.text).join("\n");

function renderLine(l: Line, text: string, key: number) {
  return (
    <span key={key} className={l.cls ? `t-${l.cls}` : undefined}>
      {text}
      {"\n"}
    </span>
  );
}

export function Terminal() {
  const reduced = useReducedMotion();
  const box = useRef<HTMLDivElement>(null);
  const [started, setStarted] = useState(false);
  const [run, setRun] = useState(0);
  // lines fully shown, and characters shown of the line being typed
  const [pos, setPos] = useState({ line: 0, chars: 0 });
  const done = pos.line >= terminalScript.length;

  // Start when scrolled into view.
  useEffect(() => {
    const el = box.current;
    if (!el || reduced) return;
    const io = new IntersectionObserver(([e]) => e.isIntersecting && (setStarted(true), io.disconnect()), { threshold: 0.35 });
    io.observe(el);
    return () => io.disconnect();
  }, [reduced]);

  useEffect(() => {
    if (reduced || !started) return;
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout>;
    const step = (line: number, chars: number) => {
      if (cancelled) return;
      setPos({ line, chars });
      if (line >= terminalScript.length) return;
      const l = terminalScript[line];
      const typed = l.cls === "prompt";
      if (typed && chars < l.text.length) {
        timer = setTimeout(() => step(line, chars + 1), 28);
      } else {
        timer = setTimeout(() => step(line + 1, 0), (typed ? 250 : 90) + (l.pause ?? 0));
      }
    };
    step(0, 0);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [reduced, started, run]);

  const replay = () => {
    setPos({ line: 0, chars: 0 });
    setStarted(true);
    setRun((n) => n + 1);
  };

  const shownLines = reduced ? terminalScript.length : pos.line;
  return (
    <div ref={box}>
      <div className="term overflow-hidden">
        <div className="flex items-center justify-between border-b px-3 py-2" style={{ borderColor: "#262e35" }}>
          <span className="font-mono text-xs t-dim" style={{ color: "#9aa7b0" }}>
            indie: shortened real runs
          </span>
          {!reduced && (
            <button type="button" onClick={replay} className="inline-flex h-8 items-center gap-1 rounded-md border px-2 text-xs" style={{ borderColor: "#6a7884", color: "#d6dee3" }} aria-label="Replay the terminal demo">
              <RotateCcw size={14} aria-hidden /> Replay
            </button>
          )}
        </div>
        {/* The animated copy is hidden from screen readers; they get the whole text once, below. */}
        <pre aria-hidden className={`min-h-[26rem] overflow-x-auto p-4 ${done || reduced ? "" : "caret"}`}>
          {terminalScript.slice(0, shownLines).map((l, i) => renderLine(l, l.text, i))}
          {!reduced && !done && terminalScript[pos.line]?.cls === "prompt" && renderLine(terminalScript[pos.line], terminalScript[pos.line].text.slice(0, pos.chars), -1)}
        </pre>
        <pre className="sr-only">{fullText}</pre>
      </div>
    </div>
  );
}
