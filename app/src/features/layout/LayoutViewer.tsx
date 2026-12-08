// The in-app layout viewer: a large KLayout render of a flow run's GDS (in the PDK's colours when
// its layer file is found), panned and zoomed like the schematic: a pinch zooms, a two-finger
// swipe or a drag pans. "Open in KLayout" hands the same run to the full tool.

import { useEffect, useRef, useState } from "react";

import { useStore } from "../../core/store.ts";
import { Button, EmptyState, icons } from "../../ui/index.ts";
import { runFlow } from "../flow/api.ts";
import { fitView, wheelView, zoomAt } from "../schematic/view.ts";
import type { View } from "../schematic/view.ts";
import { openRun, runView, useLayout, viewerStore } from "./api.ts";

import "../viewer-chrome.css";
import "./layout.css";

const CLICK_SLOP = 3;
const runName = (dir: string) => dir.split(/[\\/]/).filter(Boolean).at(-1) ?? dir;

export function LayoutViewer() {
  const runDir = useStore(viewerStore, (s) => s.runDir);
  const busy = useLayout((s) => s.busy);
  const [image, setImage] = useState<{ url: string } | { error: string } | null>(null);
  const [size, setSize] = useState<{ w: number; h: number } | null>(null);
  const [view, setView] = useState<View>({ x: 0, y: 0, k: 1 });
  const viewport = useRef<HTMLDivElement>(null);
  const drag = useRef<{ x: number; y: number; vx: number; vy: number; moved: boolean } | null>(null);

  useEffect(() => {
    setImage(null);
    setSize(null);
    if (!runDir) return;
    let live = true;
    runView(runDir).then(
      (url) => live && setImage({ url }),
      (e: unknown) => live && setImage({ error: e instanceof Error ? e.message : String(e) }),
    );
    return () => {
      live = false;
    };
  }, [runDir]);

  const viewportSize = () => {
    const r = viewport.current?.getBoundingClientRect();
    return { w: r?.width || 800, h: r?.height || 600 };
  };
  const fit = (s = size) => s && setView(fitView(s, viewportSize(), 16, 1));

  // A wheel listener must be non-passive to stop the page from scrolling.
  useEffect(() => {
    const el = viewport.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const rect = el.getBoundingClientRect();
      setView((v) => wheelView(v, e, e.clientX - rect.left, e.clientY - rect.top));
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  });

  const zoomBy = (factor: number) => {
    const s = viewportSize();
    setView((v) => zoomAt(v, factor, s.w / 2, s.h / 2));
  };

  if (!runDir)
    return (
      <div className="vw ui-scope">
        <EmptyState
          icon={<icons.Layers size={24} />}
          title="No finished flow run yet"
          hint="Run the flow on the Implement stage; its layout shows here when it finishes."
          action={
            <Button variant="primary" onClick={() => void runFlow()}>
              Run flow
            </Button>
          }
        />
      </div>
    );

  return (
    <div className="vw ui-scope layv">
      <div className="vw-bar" role="toolbar" aria-label="Layout view">
        <icons.Layers size={16} aria-hidden="true" />
        <h2 className="vw-bar__title lay-title" title={runDir}>
          Layout · {runName(runDir)}
        </h2>
        <span className="vw-spacer" />
        <Button variant="icon" label="Zoom out" disabled={!size} onClick={() => zoomBy(1 / 1.4)}>
          <icons.Minus size={14} aria-hidden="true" />
        </Button>
        <Button variant="icon" label="Zoom in" disabled={!size} onClick={() => zoomBy(1.4)}>
          <icons.Plus size={14} aria-hidden="true" />
        </Button>
        <Button disabled={!size} onClick={() => fit()}>
          Fit
        </Button>
        <span className="vw-sep" />
        <Button disabled={busy} onClick={() => void openRun(runDir)} title="Open this run in KLayout: layers, measuring, cell names">
          <icons.ExternalLink size={14} aria-hidden="true" />
          Open in KLayout
        </Button>
      </div>
      <div
        ref={viewport}
        className="layv__viewport"
        data-testid="layout-viewport"
        onPointerDown={(e) => {
          if (e.button !== 0) return;
          drag.current = { x: e.clientX, y: e.clientY, vx: view.x, vy: view.y, moved: false };
          e.currentTarget.setPointerCapture?.(e.pointerId);
        }}
        onPointerMove={(e) => {
          const d = drag.current;
          if (!d) return;
          const dx = e.clientX - d.x;
          const dy = e.clientY - d.y;
          if (!d.moved && Math.hypot(dx, dy) < CLICK_SLOP) return;
          d.moved = true;
          setView((v) => ({ ...v, x: d.vx + dx, y: d.vy + dy }));
        }}
        onPointerUp={(e) => {
          drag.current = null;
          e.currentTarget.releasePointerCapture?.(e.pointerId);
        }}
        onPointerCancel={() => (drag.current = null)}
        onDoubleClick={() => fit()}
      >
        {!image && (
          <p className="layv__note" role="status">
            <icons.LoaderCircle size={16} className="vw-spin" aria-hidden="true" />
            Rendering the layout with KLayout (once per run)...
          </p>
        )}
        {image && "error" in image && (
          <div className="vw-notice vw-notice--error layv__note" role="alert">
            <icons.CircleAlert size={14} aria-hidden="true" />
            {image.error}
          </div>
        )}
        {image && "url" in image && (
          <img
            className="layv__img"
            src={image.url}
            alt={`Layout of ${runName(runDir)}`}
            draggable={false}
            data-testid="layout-image"
            style={{ transform: `translate(${view.x}px, ${view.y}px) scale(${view.k})`, imageRendering: view.k >= 1 ? "pixelated" : "auto" }}
            onLoad={(e) => {
              const s = { w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight };
              setSize(s);
              fit(s);
            }}
          />
        )}
      </div>
    </div>
  );
}
