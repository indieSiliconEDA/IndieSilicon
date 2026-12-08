// The schematic tab: toolbar (breadcrumb, search, zoom, refresh), the pan/zoom canvas drawn by
// netlistsvg, and the module hierarchy that takes the canvas' place when a module is too big.

import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { Button, EmptyState, icons } from "../../ui/index.ts";

import {
  cancelSchematic,
  currentModule,
  currentModuleName,
  forceRender,
  generateSchematic,
  openSourceOf,
  schematicStore,
  selectItem,
  showModule,
  useSchematic,
} from "./api.ts";
import { Hierarchy } from "./Hierarchy.tsx";
import { displayModuleName, guardModule, moduleNetlist, searchModule } from "./model.ts";
import type { SearchHit } from "./model.ts";
import { renderNetlistSvg } from "./render.ts";
import { adoptSvg, cellBox, prepareSvg, wiresBox, wiresOfNet } from "./svg.ts";
import type { PreparedSvg } from "./svg.ts";
import type { SchematicData } from "./types.ts";
import { centerOn, fitView, zoomAt } from "./view.ts";
import type { View } from "./view.ts";

import "../viewer-chrome.css";
import "./schematic.css";

/** Pointer movement below this many pixels is a click, not a pan. */
const CLICK_SLOP = 4;
const ZOOM_STEP = 1.25;

type Drawing = { kind: "none" } | { kind: "drawing" } | { kind: "ready"; prepared: PreparedSvg } | { kind: "error"; message: string };

export function SchematicTab() {
  const status = useSchematic((s) => s.status);
  const error = useSchematic((s) => s.error);
  const notice = useSchematic((s) => s.notice);
  const data = useSchematic((s) => s.data);
  const trail = useSchematic((s) => s.trail);
  const forced = useSchematic((s) => s.forced);
  const selected = useSchematic((s) => s.selected);
  const lineItems = useSchematic((s) => s.lineItems);
  const moduleName = useSchematic(currentModuleName);
  const module = useSchematic((s) => currentModule(s));

  // The tree is open for one module at a time: moving to another module closes it.
  const [treeFor, setTreeFor] = useState<string | null>(null);
  const showTree = treeFor !== null && treeFor === moduleName;
  const guard = useMemo(() => (module ? guardModule(module, !!(moduleName && forced[moduleName])) : null), [module, moduleName, forced]);
  const canDraw = guard?.kind === "render";
  const treeShown = showTree || (guard !== null && guard.kind !== "render");

  const [view, setView] = useState<View>({ x: 0, y: 0, k: 1 });
  const viewport = useRef<HTMLDivElement | null>(null);
  const stage = useRef<HTMLDivElement | null>(null);

  const viewportSize = () => {
    const el = viewport.current;
    return { w: el?.clientWidth || 800, h: el?.clientHeight || 500 };
  };

  // What is on screen, for handlers that must not re-subscribe on every render.
  const live = useRef<{ prepared: PreparedSvg | null; module: string | null }>({ prepared: null, module: null });

  /** Centres on what the store asks for (search results, "Show in schematic"), once per request. */
  const handledFocus = useRef(0);
  const applyFocus = useCallback((prepared: PreparedSvg, forModule: string) => {
    const s = schematicStore.get();
    const focus = s.focus;
    if (!focus || handledFocus.current === focus.nonce || currentModuleName(s) !== forModule) return;
    handledFocus.current = focus.nonce;
    let box = null;
    if (focus.selection.kind === "cell") {
      const g = prepared.cells.get(focus.selection.name);
      box = g ? cellBox(g) : null;
    } else {
      const net = currentModule(s)?.nets.find((n) => n.name === focus.selection.name);
      box = net ? wiresBox(wiresOfNet(prepared, net.bits)) : null;
    }
    if (box) setView((v) => centerOn(v, box, viewportSize()));
  }, []);

  useEffect(
    () =>
      schematicStore.subscribe(() => {
        const { prepared, module: m } = live.current;
        if (prepared && m) applyFocus(prepared, m);
      }),
    [applyFocus],
  );

  // ---- draw the current module ----------------------------------------------------------

  // The outcome is keyed by what it was drawn from, so a stale one is never shown.
  const [result, setResult] = useState<{ data: SchematicData; module: string; drawing: Drawing } | null>(null);
  const drawing = useMemo<Drawing>(
    () => (!canDraw ? { kind: "none" } : result && result.data === data && result.module === moduleName ? result.drawing : { kind: "drawing" }),
    [canDraw, result, data, moduleName],
  );

  useEffect(() => {
    if (!data || !moduleName || !canDraw) return;
    let stale = false;
    const done = (d: Drawing) => setResult({ data, module: moduleName, drawing: d });
    renderNetlistSvg(moduleNetlist(data, moduleName)).then(
      (text) => {
        if (stale) return;
        const prepared = prepareSvg(text);
        if (!prepared) {
          done({ kind: "error", message: "The layout engine returned something that is not an SVG." });
          return;
        }
        done({ kind: "ready", prepared });
        setView(fitView({ w: prepared.width, h: prepared.height }, viewportSize()));
        applyFocus(prepared, moduleName);
      },
      (e: unknown) => {
        if (!stale) done({ kind: "error", message: e instanceof Error ? e.message : String(e) });
      },
    );
    return () => {
      stale = true;
    };
  }, [data, moduleName, canDraw, applyFocus]);

  // Mount the drawing in the stage (it is a different div after the hierarchy was shown).
  useEffect(() => {
    live.current = { prepared: drawing.kind === "ready" ? drawing.prepared : null, module: moduleName };
    const el = stage.current;
    if (!el) return;
    if (drawing.kind !== "ready") {
      el.replaceChildren();
      return;
    }
    const { prepared } = drawing;
    el.replaceChildren(adoptSvg(document, prepared));
    el.style.width = `${prepared.width}px`;
    el.style.height = `${prepared.height}px`;
  }, [drawing, treeShown, moduleName]);

  // Selection and editor-line highlights are classes on the SVG elements.
  useEffect(() => {
    if (drawing.kind !== "ready") return;
    const { prepared } = drawing;
    const marked: Element[] = [];
    const mark = (el: Element | undefined | null, cls: string) => {
      if (!el) return;
      el.classList.add(cls);
      marked.push(el);
    };
    for (const name of lineItems) mark(prepared.cells.get(name), "sch-line");
    if (selected?.kind === "cell") mark(prepared.cells.get(selected.name), "sch-sel");
    if (selected?.kind === "net") {
      const net = module?.nets.find((n) => n.name === selected.name);
      for (const el of net ? wiresOfNet(prepared, net.bits) : []) mark(el, "sch-net");
    }
    return () => {
      for (const el of marked) el.classList.remove("sch-line", "sch-sel", "sch-net");
    };
  }, [drawing, selected, lineItems, module]);

  // ---- pan, zoom and clicks -------------------------------------------------------------

  // A wheel listener must be non-passive to stop the page from scrolling.
  useEffect(() => {
    const el = viewport.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const rect = el.getBoundingClientRect();
      // A touchpad pinch arrives as ctrl+wheel with small deltas, so it gets a stronger factor
      // (clamped, so ctrl with a mouse wheel's large steps does not jump).
      const factor = e.ctrlKey ? Math.exp(-Math.max(-40, Math.min(40, e.deltaY)) * 0.01) : Math.exp(-e.deltaY * 0.0015);
      setView((v) => zoomAt(v, factor, e.clientX - rect.left, e.clientY - rect.top));
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  });

  const cellOf = (target: EventTarget | null): string | null => {
    const g = (target as Element | null)?.closest?.('g[id^="cell_"]');
    return g ? g.id.slice(5) : null;
  };

  // The cell is read at pointer-down: with pointer capture, pointer-up, click and double-click target the viewport.
  const drag = useRef<{ x: number; y: number; vx: number; vy: number; moved: boolean; cell: string | null } | null>(null);
  const downCell = useRef<string | null>(null);

  const onPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    downCell.current = cellOf(e.target);
    drag.current = { x: e.clientX, y: e.clientY, vx: view.x, vy: view.y, moved: false, cell: downCell.current };
    e.currentTarget.setPointerCapture?.(e.pointerId);
  };

  const onPointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d) return;
    const dx = e.clientX - d.x;
    const dy = e.clientY - d.y;
    if (!d.moved && Math.hypot(dx, dy) < CLICK_SLOP) return;
    d.moved = true;
    setView((v) => ({ ...v, x: d.vx + dx, y: d.vy + dy }));
  };

  const onPointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    drag.current = null;
    e.currentTarget.releasePointerCapture?.(e.pointerId);
    if (!d || d.moved) return;
    const name = d.cell;
    if (!name) {
      selectItem(null);
      return;
    }
    selectItem({ kind: "cell", name });
    void openSourceOf(name);
  };

  const onDoubleClick = (e: React.MouseEvent<HTMLDivElement>) => {
    const name = cellOf(e.target) ?? downCell.current;
    const instance = name ? module?.cells.find((c) => c.name === name)?.instance_of : null;
    if (instance) showModule(instance);
  };

  const zoomBy = (factor: number) => {
    const s = viewportSize();
    setView((v) => zoomAt(v, factor, s.w / 2, s.h / 2));
  };

  const fit = () => {
    const p = live.current.prepared;
    if (p) setView(fitView({ w: p.width, h: p.height }, viewportSize()));
  };

  // ---- search ---------------------------------------------------------------------------

  const [query, setQuery] = useState("");
  const hits = useMemo(() => (module ? searchModule(module, query) : []), [module, query]);

  const pick = (hit: SearchHit) => {
    selectItem({ kind: hit.kind === "net" ? "net" : "cell", name: hit.name }, { focus: true });
    setQuery("");
  };

  // ---- render ---------------------------------------------------------------------------

  const running = status === "running";
  const cells = module?.cells.length ?? 0;

  const drawable = canDraw && drawing.kind === "ready";

  return (
    <div className="sch vw ui-scope">
      <div className="vw-bar" role="toolbar" aria-label="Schematic">
        <nav className="sch__crumbs" aria-label="Module path">
          {trail.length === 0 && <span className="vw-dim">Schematic</span>}
          {trail.map((m, i) => (
            <span key={m} className="sch__crumb">
              {i > 0 && <icons.ChevronRight size={14} className="sch__crumb-sep" aria-hidden="true" />}
              {i < trail.length - 1 ? (
                <button type="button" className="vw-link" onClick={() => showModule(m)}>
                  {displayModuleName(m)}
                </button>
              ) : (
                <strong>{displayModuleName(m)}</strong>
              )}
            </span>
          ))}
          {module && (
            <span className="vw-dim sch__count">
              {cells} cell{cells === 1 ? "" : "s"}
            </span>
          )}
        </nav>
        <span className="vw-spacer" />
        <div className="sch__search">
          <input
            className="vw-input sch__input"
            placeholder="Find cell or net"
            aria-label="Find cell or net"
            value={query}
            disabled={!module}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") setQuery("");
              if (e.key === "Enter" && hits[0]) pick(hits[0]);
            }}
          />
          {query.trim() !== "" && (
            <ul className="sch__hits" role="listbox" aria-label="Search results">
              {hits.length === 0 && <li role="presentation" className="sch__hit sch__hit--none">No cell or net matches</li>}
              {hits.map((h) => (
                <li key={`${h.kind}:${h.name}`} role="presentation">
                  <button type="button" className="sch__hit" role="option" aria-selected={false} onClick={() => pick(h)}>
                    <span className="sch__hit-kind">{h.kind}</span>
                    <span className="sch__hit-name">{h.name}</span>
                    <span className="vw-dim">{h.detail}</span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
        <span className="vw-sep" aria-hidden="true" />
        <Button variant="icon" label="Zoom out" disabled={!drawable} onClick={() => zoomBy(1 / ZOOM_STEP)}>
          <icons.ZoomOut size={16} aria-hidden="true" />
        </Button>
        <Button variant="icon" label="Zoom in" disabled={!drawable} onClick={() => zoomBy(ZOOM_STEP)}>
          <icons.ZoomIn size={16} aria-hidden="true" />
        </Button>
        <Button variant="ghost" disabled={!drawable} onClick={fit}>
          <icons.Maximize size={14} aria-hidden="true" />
          Fit
        </Button>
        <Button variant="ghost" disabled={!module || guard?.kind !== "render"} onClick={() => setTreeFor(showTree ? null : moduleName)} aria-pressed={showTree}>
          <icons.Network size={14} aria-hidden="true" />
          Hierarchy
        </Button>
        <span className="vw-sep" aria-hidden="true" />
        {running ? (
          <Button onClick={() => void cancelSchematic()}>
            <icons.Square size={14} aria-hidden="true" />
            Cancel
          </Button>
        ) : (
          <Button onClick={() => void generateSchematic()} title="Run Yosys again on the saved sources">
            <icons.RefreshCw size={14} aria-hidden="true" />
            Refresh
          </Button>
        )}
      </div>

      {notice && (
        <div className="vw-notice" role="status">
          <icons.Info size={14} aria-hidden="true" />
          {notice}
        </div>
      )}

      <div className="sch__body">
        {running && !data && (
          <div className="vw-state">
            <EmptyState icon={<icons.LoaderCircle size={32} className="vw-spin" />} title="Building the schematic" hint="Running Yosys (read, proc, opt) ..." />
          </div>
        )}
        {status === "error" && !running && (
          <div className="vw-state vw-state--error" role="alert">
            <EmptyState
              icon={<icons.CircleAlert size={32} />}
              title="No schematic"
              hint="The Yosys log is in the run directory. Fix the error, then try again."
              action={
                <div className="vw-stack">
                  <pre className="vw-state__detail">{error}</pre>
                  <Button variant="primary" onClick={() => void generateSchematic()}>
                    <icons.RefreshCw size={14} aria-hidden="true" />
                    Try again
                  </Button>
                </div>
              }
            />
          </div>
        )}
        {status === "idle" && (
          <div className="vw-state">
            <EmptyState
              icon={<icons.CircuitBoard size={32} />}
              title="No schematic yet"
              hint="Yosys reads your sources and draws the top module as gates and wires."
              action={
                <Button variant="primary" onClick={() => void generateSchematic()}>
                  <icons.Play size={14} aria-hidden="true" />
                  Build schematic
                </Button>
              }
            />
          </div>
        )}

        {data && module && treeShown && <Hierarchy guard={guard} onDrawAnyway={() => moduleName && forceRender(moduleName)} />}

        {data && module && !treeShown && (
          <div
            ref={viewport}
            className="sch__viewport"
            onPointerDown={onPointerDown}
            onPointerMove={onPointerMove}
            onPointerUp={onPointerUp}
            onPointerCancel={() => (drag.current = null)}
            onDoubleClick={onDoubleClick}
            data-testid="schematic-viewport"
          >
            <div ref={stage} className="sch__stage" style={{ transform: `translate(${view.x}px, ${view.y}px) scale(${view.k})` }} data-testid="schematic-stage" />
            {drawing.kind === "drawing" && (
              <div className="sch__overlay" role="status">
                <icons.LoaderCircle size={14} className="vw-spin" aria-hidden="true" />
                Laying out {cells} cells ...
              </div>
            )}
            {drawing.kind === "error" && (
              <div className="vw-state vw-state--error sch__cover" role="alert">
                <EmptyState icon={<icons.CircleAlert size={32} />} title="Could not draw this module" hint="Open the hierarchy to pick another module, or refresh the schematic." action={<pre className="vw-state__detail">{drawing.message}</pre>} />
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
