// The module hierarchy: what the schematic tab shows instead of a drawing when the current module
// is too big, and on request ("Hierarchy"). Each row opens that module's own schematic.

import { Button, icons } from "../../ui/index.ts";
import { currentModule, currentModuleName, showModule, useSchematic } from "./api.ts";
import { AUTO_RENDER_LIMIT, HARD_RENDER_LIMIT, displayModuleName, hierarchy, totalCells } from "./model.ts";
import type { Guard, HierNode } from "./model.ts";

function Row({ node, depth }: { node: HierNode; depth: number }) {
  const label = displayModuleName(node.module);
  return (
    <>
      <li className="sch-tree__row" style={{ paddingLeft: `calc(var(--space-3) + ${depth} * var(--space-4))` }}>
        <button type="button" className="vw-link sch-tree__open" onClick={() => showModule(node.module)} title={`Show the schematic of ${label}`}>
          {node.instance ? <span className="sch-tree__instance">{node.instance}</span> : null}
          <span className={node.instance ? "vw-dim" : ""}>{label}</span>
        </button>
        <span className="vw-dim sch-tree__count">
          {node.cells} cell{node.cells === 1 ? "" : "s"}
          {node.children.length > 0 ? `, ${totalCells(node)} with children` : ""}
          {node.cyclic ? ", recursive" : ""}
        </span>
      </li>
      {node.children.map((c) => (
        <Row key={`${c.instance}:${c.module}`} node={c} depth={depth + 1} />
      ))}
    </>
  );
}

export function Hierarchy({ guard, onDrawAnyway }: { guard: Guard | null; onDrawAnyway: () => void }) {
  const data = useSchematic((s) => s.data);
  const name = useSchematic(currentModuleName);
  const module = useSchematic((s) => currentModule(s));
  const tree = data && name ? hierarchy(data.index, name) : null;
  const label = name ? displayModuleName(name) : "";

  return (
    <div className="sch-tree ui-scope">
      {guard?.kind === "confirm" && (
        <div className="sch-tree__msg">
          <h3>{label} is big</h3>
          <p>
            It has {guard.cells} cells; drawing more than {AUTO_RENDER_LIMIT} at once is slow and hard to read. Open one of the modules below, or draw it anyway.
          </p>
          <Button variant="primary" onClick={onDrawAnyway}>
            <icons.Play size={14} aria-hidden="true" />
            Draw {guard.cells} cells anyway
          </Button>
        </div>
      )}
      {guard?.kind === "refuse" && (
        <div className="sch-tree__msg">
          <h3>{label} is too big to draw</h3>
          <p>
            It has {guard.cells} cells, above the limit of {HARD_RENDER_LIMIT}. Open one of the modules below.
            {tree && tree.children.length === 0 ? " It has no submodules; split the design to see it as a schematic." : ""}
          </p>
        </div>
      )}
      {guard?.kind === "empty" && (
        <div className="sch-tree__msg">
          <h3>{label} has nothing to draw</h3>
          <p>It is a black box or its definition was not found, so Yosys left it empty.</p>
        </div>
      )}
      {tree && tree.children.length > 0 && (
        <ul className="sch-tree__list" aria-label="Module hierarchy">
          <Row node={tree} depth={0} />
        </ul>
      )}
      {tree && tree.children.length === 0 && guard?.kind === "render" && <div className="sch-tree__msg">{label} has no submodules.</div>}
      {module && data && data.index.modules.length > 1 && (
        <details className="sch-tree__all">
          <summary>All modules ({data.index.modules.length})</summary>
          <ul className="sch-tree__list">
            {data.index.modules.map((m) => (
              <li key={m.name} className="sch-tree__row">
                <button type="button" className="vw-link sch-tree__open" onClick={() => showModule(m.name)}>
                  {displayModuleName(m.name)}
                </button>
                <span className="vw-dim sch-tree__count">{m.cells.length} cells</span>
              </li>
            ))}
          </ul>
        </details>
      )}
    </div>
  );
}
