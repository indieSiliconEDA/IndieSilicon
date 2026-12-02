// A fixed-row-height table that renders only the rows in view (the app has no windowing
// library, and a DRC or timing report can hold thousands of rows). The viewport height is a
// prop, not measured, so it behaves the same in jsdom tests.

import { useState } from "react";
import type { ReactNode } from "react";

export interface Column<T> {
  header: string;
  /** CSS grid track, e.g. `1fr` or `80px`. */
  width: string;
  cell: (row: T) => ReactNode;
  align?: "right";
}

const OVERSCAN = 4;

export function VirtualTable<T>({
  label,
  rows,
  columns,
  height = 260,
  rowHeight = 26,
  selected,
  onSelect,
}: {
  label: string;
  rows: readonly T[];
  columns: Column<T>[];
  height?: number;
  rowHeight?: number;
  selected?: number;
  onSelect?: (index: number) => void;
}) {
  const [top, setTop] = useState(0);
  const start = Math.max(0, Math.floor(top / rowHeight) - OVERSCAN);
  const end = Math.min(rows.length, Math.ceil((top + height) / rowHeight) + OVERSCAN);
  const grid = { gridTemplateColumns: columns.map((c) => c.width).join(" ") };
  const align = (c: Column<T>) => (c.align === "right" ? " sig-vt__cell--right" : "");

  return (
    <div className="sig-vt" role="table" aria-label={label} aria-rowcount={rows.length + 1}>
      <div className="sig-vt__head" role="row" style={grid}>
        {columns.map((c) => (
          <div key={c.header} role="columnheader" className={`sig-vt__cell${align(c)}`}>
            {c.header}
          </div>
        ))}
      </div>
      <div
        className="sig-vt__body"
        role="rowgroup"
        // Rows are focusable only when they can be selected; otherwise the scroll area itself takes focus (keyboard scrolling).
        tabIndex={onSelect ? undefined : 0}
        aria-label={onSelect ? undefined : `${label} rows`}
        style={{ maxHeight: height }}
        onScroll={(e) => setTop(e.currentTarget.scrollTop)}
      >
        <div style={{ height: rows.length * rowHeight, position: "relative" }}>
          {rows.slice(start, end).map((row, k) => {
            const i = start + k;
            return (
              <div
                key={i}
                role="row"
                aria-rowindex={i + 2}
                aria-selected={onSelect ? selected === i : undefined}
                tabIndex={onSelect ? 0 : undefined}
                className={`sig-vt__row${selected === i ? " sig-vt__row--selected" : ""}${onSelect ? " sig-vt__row--click" : ""}`}
                style={{ ...grid, position: "absolute", top: i * rowHeight, height: rowHeight, left: 0, right: 0 }}
                onClick={onSelect ? () => onSelect(i) : undefined}
                onKeyDown={onSelect ? (e) => (e.key === "Enter" || e.key === " ") && (e.preventDefault(), onSelect(i)) : undefined}
              >
                {columns.map((c) => (
                  <div key={c.header} role="cell" className={`sig-vt__cell${align(c)}`}>
                    {c.cell(row)}
                  </div>
                ))}
              </div>
            );
          })}
        </div>
      </div>
      {rows.length === 0 && <div className="sig-vt__empty">Nothing to list.</div>}
    </div>
  );
}
