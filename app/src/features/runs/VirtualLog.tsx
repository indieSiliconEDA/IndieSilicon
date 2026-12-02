// A fixed-line-height log viewer that renders only the lines in view (a log can hold tens of thousands
// of lines). Lines do not wrap, so every line is one row tall and the window is plain arithmetic.
// `fallbackHeight` is used until the element can be measured (it is always the case in jsdom).

import { useEffect, useImperativeHandle, useLayoutEffect, useRef, useState } from "react";
import type { Ref } from "react";

export interface LogLine {
  kind: "stdout" | "stderr" | "command" | "info";
  text: string;
}

export const LINE_HEIGHT = 18;
const OVERSCAN = 6;

export interface LogViewHandle {
  /** Scrolls so that `line` is in the middle of the view. */
  reveal(line: number): void;
}

/** `text` with the parts equal to `query` (case-insensitive) wrapped in <mark>. */
function marked(text: string, query: string) {
  if (!query) return text;
  const lower = text.toLowerCase();
  const q = query.toLowerCase();
  const parts: React.ReactNode[] = [];
  let at = 0;
  for (let i = lower.indexOf(q); i >= 0; i = lower.indexOf(q, at)) {
    if (i > at) parts.push(text.slice(at, i));
    parts.push(<mark key={i}>{text.slice(i, i + q.length)}</mark>);
    at = i + q.length;
  }
  return at === 0 ? text : [...parts, text.slice(at)];
}

export function VirtualLog({
  lines,
  query,
  matches,
  current,
  follow,
  onFollowChange,
  fallbackHeight,
  handle,
}: {
  lines: readonly LogLine[];
  query: string;
  /** Sorted line indexes that contain `query`. */
  matches: readonly number[];
  /** Index into `matches` of the active match, or -1. */
  current: number;
  follow: boolean;
  onFollowChange: (follow: boolean) => void;
  fallbackHeight: number;
  handle?: Ref<LogViewHandle>;
}) {
  const box = useRef<HTMLDivElement | null>(null);
  const [top, setTop] = useState(0);
  const [height, setHeight] = useState(fallbackHeight);
  const matchSet = new Set(matches);
  const activeLine = current >= 0 ? matches[current] : -1;

  useLayoutEffect(() => {
    const el = box.current;
    if (!el || typeof ResizeObserver === "undefined") return setHeight(fallbackHeight);
    const measure = () => setHeight(el.clientHeight || fallbackHeight);
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [fallbackHeight]);

  // Follow the output: stick to the end while new lines arrive.
  useEffect(() => {
    const el = box.current;
    if (!el || !follow) return;
    el.scrollTop = el.scrollHeight;
    setTop(el.scrollTop);
  }, [lines.length, follow]);

  useImperativeHandle(
    handle,
    () => ({
      reveal(line: number) {
        const el = box.current;
        if (!el) return;
        el.scrollTop = Math.max(0, line * LINE_HEIGHT - (el.clientHeight || fallbackHeight) / 2);
        setTop(el.scrollTop);
      },
    }),
    [fallbackHeight],
  );

  const start = Math.max(0, Math.floor(top / LINE_HEIGHT) - OVERSCAN);
  const end = Math.min(lines.length, Math.ceil((top + height) / LINE_HEIGHT) + OVERSCAN);

  return (
    <div
      ref={box}
      className="logv"
      role="region"
      aria-label="Log output"
      tabIndex={0}
      onScroll={(e) => {
        const el = e.currentTarget;
        setTop(el.scrollTop);
        // Scrolling up to read something ends follow mode; reaching the end again does not restart it.
        if (follow && el.scrollHeight - el.scrollTop - el.clientHeight > LINE_HEIGHT * 2) onFollowChange(false);
      }}
    >
      <div className="logv__space" style={{ height: lines.length * LINE_HEIGHT }}>
        {lines.slice(start, end).map((l, k) => {
          const i = start + k;
          const isMatch = matchSet.has(i);
          return (
            <div
              key={i}
              className={`logv__line logv__line--${l.kind}${isMatch ? " logv__line--match" : ""}${i === activeLine ? " logv__line--current" : ""}`}
              style={{ top: i * LINE_HEIGHT, height: LINE_HEIGHT }}
              title={l.text.length > 100 ? l.text : undefined}
            >
              {isMatch ? marked(l.text, query) : l.text || " "}
            </div>
          );
        })}
      </div>
    </div>
  );
}
