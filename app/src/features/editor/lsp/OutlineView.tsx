import { useState } from "react";

import { baseName } from "../../../core/paths.ts";
import { useStore } from "../../../core/store.ts";
import { openFile } from "../api.ts";
import { outlineStore } from "./outline.ts";
import { SYMBOL_KIND_NAMES } from "./protocol.ts";
import type { OutlineItem } from "./protocol.ts";

export function OutlineIcon() {
  return (
    <svg width={22} height={22} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M4 6h16M8 12h12M12 18h8" />
    </svg>
  );
}

function Rows({ items, depth, path }: { items: OutlineItem[]; depth: number; path: string }) {
  const [collapsed, setCollapsed] = useState<Set<string>>(() => new Set());
  return (
    <>
      {items.map((it, i) => {
        const id = `${it.name}:${it.line}:${i}`;
        const hasKids = it.children.length > 0;
        const closed = collapsed.has(id);
        return (
          <div key={id}>
            <div className="lsp-outline__row" style={{ paddingLeft: 8 + depth * 14 }}>
              <button
                type="button"
                className="lsp-outline__chev"
                aria-label={closed ? "Expand" : "Collapse"}
                disabled={!hasKids}
                onClick={() =>
                  setCollapsed((prev) => {
                    const next = new Set(prev);
                    if (next.has(id)) next.delete(id);
                    else next.add(id);
                    return next;
                  })
                }
              >
                {hasKids ? (closed ? "▸" : "▾") : ""}
              </button>
              <button type="button" className="lsp-outline__item" title={`${SYMBOL_KIND_NAMES[it.kind] ?? "symbol"} at line ${it.line}`} onClick={() => void openFile(path, { line: it.line, column: it.column })}>
                <span className="lsp-outline__name">{it.name}</span>
                {it.detail && <span className="lsp-outline__detail dim">{it.detail}</span>}
                <span className="lsp-outline__kind dim">{SYMBOL_KIND_NAMES[it.kind] ?? ""}</span>
              </button>
            </div>
            {hasKids && !closed && <Rows items={it.children} depth={depth + 1} path={path} />}
          </div>
        );
      })}
    </>
  );
}

export function OutlineView() {
  const { path, items, loading, note } = useStore(outlineStore);
  return (
    <div className="sidebar-body">
      <div className="sidebar-title">
        <span className="sidebar-title__text">Outline{path ? `: ${baseName(path)}` : ""}</span>
      </div>
      {!path && <div className="empty-hint">Open a Verilog or SystemVerilog file to see its modules, ports and signals.</div>}
      {path && items.length === 0 && <div className="empty-hint">{loading ? "Reading symbols..." : (note ?? "No symbols found.")}</div>}
      {path && items.length > 0 && (
        <div className="lsp-outline" role="tree">
          <Rows key={path} items={items} depth={0} path={path} />
        </div>
      )}
    </div>
  );
}
