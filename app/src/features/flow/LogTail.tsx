// A virtualised log: only the rows in view are in the DOM, so a step that prints 5000 lines costs
// the same as one that prints 50. Rows have a fixed height. The view follows the tail until the user
// scrolls up, and follows again when they scroll back to the bottom.

import { useEffect, useLayoutEffect, useRef, useState } from "react";

export const ROW_HEIGHT = 18;
const OVERSCAN = 8;
/** Used while the element has no layout (before the first paint, in jsdom). */
const FALLBACK_HEIGHT = 360;

export function LogTail({ lines }: { lines: string[] }) {
  const box = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [height, setHeight] = useState(FALLBACK_HEIGHT);
  const [follow, setFollow] = useState(true);

  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const measure = () => setHeight(el.clientHeight || FALLBACK_HEIGHT);
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const total = lines.length * ROW_HEIGHT;
  // While following, the window is the last rows, whatever the element reports.
  const top = follow ? Math.max(0, total - height) : scrollTop;

  useLayoutEffect(() => {
    const el = box.current;
    if (follow && el) el.scrollTop = el.scrollHeight;
  }, [follow, total]);

  const first = Math.max(0, Math.floor(top / ROW_HEIGHT) - OVERSCAN);
  const last = Math.min(lines.length, Math.ceil((top + height) / ROW_HEIGHT) + OVERSCAN);
  const rows = [];
  for (let i = first; i < last; i++) {
    rows.push(
      <div key={i} className="flow-log__row" style={{ top: i * ROW_HEIGHT, height: ROW_HEIGHT }}>
        {lines[i]}
      </div>,
    );
  }

  return (
    <div
      ref={box}
      className="flow-log"
      role="log"
      aria-label="Step log"
      tabIndex={0}
      onScroll={(e) => {
        const el = e.currentTarget;
        const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight <= ROW_HEIGHT * 2;
        setScrollTop(el.scrollTop);
        setFollow(atBottom);
      }}
    >
      <div className="flow-log__space" style={{ height: total }}>
        {rows}
      </div>
      {lines.length === 0 && <div className="flow-log__empty">No output yet.</div>}
    </div>
  );
}
