// Pan and zoom arithmetic of the schematic canvas. The drawing is a div with
// `transform: translate(x, y) scale(k)` and `transform-origin: 0 0`, so a point `p` of the
// drawing appears at `(x + k * p.x, y + k * p.y)` in the viewport.

import type { Box } from "./svg.ts";

export interface View {
  x: number;
  y: number;
  k: number;
}

export interface Size {
  w: number;
  h: number;
}

export const MIN_ZOOM = 0.05;
export const MAX_ZOOM = 8;

const clamp = (k: number) => Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, k));

/** Scales by `factor` around the viewport point `(px, py)`, which stays where it is. */
export function zoomAt(v: View, factor: number, px: number, py: number): View {
  const k = clamp(v.k * factor);
  const f = k / v.k;
  return { k, x: px - (px - v.x) * f, y: py - (py - v.y) * f };
}

/**
 * A wheel event on a canvas: a touchpad pinch (which the browser sends as ctrl+wheel) zooms
 * around the pointer at `(px, py)`; a two-finger swipe or a mouse wheel pans.
 */
export function wheelView(v: View, e: Pick<WheelEvent, "deltaX" | "deltaY" | "ctrlKey" | "shiftKey">, px: number, py: number): View {
  if (e.ctrlKey) {
    // A pinch has small deltas; ctrl with a mouse wheel has large ones, so the step is clamped.
    return zoomAt(v, Math.exp(-Math.max(-40, Math.min(40, e.deltaY)) * 0.01), px, py);
  }
  // Shift+wheel is the usual sideways scroll on a mouse.
  const [dx, dy] = e.shiftKey && e.deltaX === 0 ? [e.deltaY, 0] : [e.deltaX, e.deltaY];
  return { ...v, x: v.x - dx, y: v.y - dy };
}

/** The drawing centred in the viewport and as large as fits (never above `maxK`). */
export function fitView(content: Size, viewport: Size, margin = 24, maxK = 1.5): View {
  if (content.w <= 0 || content.h <= 0 || viewport.w <= 0 || viewport.h <= 0) return { x: 0, y: 0, k: 1 };
  const k = clamp(Math.min((viewport.w - 2 * margin) / content.w, (viewport.h - 2 * margin) / content.h, maxK));
  return { k, x: (viewport.w - content.w * k) / 2, y: (viewport.h - content.h * k) / 2 };
}

/**
 * Moves the view so that `box` is centred, zooming in when the current scale would show it tiny
 * (a cell is a few dozen units wide) but never zooming out.
 */
export function centerOn(v: View, box: Box, viewport: Size, minK = 1): View {
  const k = clamp(Math.max(v.k, Math.min(minK, MAX_ZOOM)));
  return { k, x: viewport.w / 2 - (box.x + box.w / 2) * k, y: viewport.h / 2 - (box.y + box.h / 2) * k };
}
