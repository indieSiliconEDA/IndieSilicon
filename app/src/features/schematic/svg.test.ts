import { describe, expect, it } from "vitest";

import { adoptSvg, cellBox, prepareSvg, wiresBox, wiresOfNet } from "./svg.ts";
import { fitView, MAX_ZOOM, MIN_ZOOM, centerOn, wheelView, zoomAt } from "./view.ts";

const SVG = `<svg xmlns="http://www.w3.org/2000/svg" xmlns:s="https://github.com/nturley/netlistsvg" width="200" height="100" onload="boom()">
  <style>svg { stroke: #000 }</style>
  <script>boom()</script>
  <foreignObject><div>x</div></foreignObject>
  <g s:type="add" transform="translate(40.5,20)" s:width="25" s:height="25" id="cell_$add$1" onclick="boom()">
    <s:alias val="$add"/>
    <circle r="12" cx="12" cy="12"/>
    <g s:x="3" s:y="5" s:pid="A"/>
  </g>
  <a href="javascript:boom()"><text>t</text></a>
  <line x1="10" y1="5" x2="30" y2="5" class="net_2,3"/>
  <line x1="30" y1="5" x2="30" y2="50" class="net_2,3"/>
  <line x1="0" y1="0" x2="5" y2="0" class="net_9"/>
</svg>`;

describe("prepareSvg", () => {
  it("drops anything executable and the skin's own style", () => {
    const p = prepareSvg(SVG)!;
    const html = new XMLSerializer().serializeToString(p.svg);
    expect(html).not.toMatch(/script|foreignObject|<style|onload|onclick|javascript:|s:alias|s:pid/i);
    expect(p.width).toBe(200);
    expect(p.height).toBe(100);
  });

  it("indexes cells by their netlist name and wires by their bits", () => {
    const p = prepareSvg(SVG)!;
    expect([...p.cells.keys()]).toEqual(["$add$1"]);
    expect(p.wires.map((w) => [...w.bits])).toEqual([[2, 3], [2, 3], [9]]);
  });

  it("returns null for text that is not SVG", () => {
    expect(prepareSvg("not xml at all")).toBeNull();
    expect(prepareSvg("<html></html>")).toBeNull();
    expect(prepareSvg("<svg><g></svg>")).toBeNull();
  });

  it("keeps the indexed elements when the drawing is moved into the page", () => {
    const p = prepareSvg(SVG)!;
    const mount = document.createElement("div");
    mount.append(adoptSvg(document, p));
    expect(mount.querySelector('g[id="cell_$add$1"]')).toBe(p.cells.get("$add$1"));
  });
});

describe("prepareSvg allowlist", () => {
  const wrap = (inner: string, rootAttrs = "") =>
    `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10" ${rootAttrs}>${inner}</svg>`;
  const html = (inner: string, rootAttrs?: string) => new XMLSerializer().serializeToString(prepareSvg(wrap(inner, rootAttrs))!.svg);

  it.each([
    ["a", '<a xlink:href="https://evil.example"><text>t</text></a>'],
    ["use", '<use xlink:href="#x"/>'],
    ["image", '<image xlink:href="https://evil.example/x.png"/>'],
    ["animate", '<rect width="1" height="1"><animate attributeName="x" to="5"/></rect>'],
    ["set", '<rect width="1" height="1"><set attributeName="onclick" to="boom()"/></rect>'],
    ["foreignObject", "<foreignObject><div>x</div></foreignObject>"],
    ["script", "<script>boom()</script>"],
    ["style", "<style>svg { fill: red }</style>"],
    ["iframe", '<iframe src="https://evil.example"/>'],
  ])("strips <%s>", (tag, inner) => {
    const out = html(inner);
    expect(out.toLowerCase()).not.toContain(`<${tag.toLowerCase()}`);
    expect(out).not.toContain("evil.example");
  });

  it("strips event handlers, javascript: urls, style attributes and external paints", () => {
    const out = html(
      '<rect width="1" height="1" onmouseover="boom()" style="fill:url(https://evil.example)" fill="url(https://evil.example/p)" stroke="url(#ok)"/><path d="M0 0L1 1" xlink:href="javascript:boom()" href="javascript:boom()"/>',
      'onload="boom()"',
    );
    expect(out).not.toMatch(/onmouseover|onload|javascript:|evil\.example|style=|href/i);
    expect(out).toContain('stroke="url(#ok)"');
    expect(out).toContain('d="M0 0L1 1"');
  });

  it("keeps what netlistsvg draws with", () => {
    const out = html(
      '<defs/><g id="cell_x" class="c" transform="translate(1,2)"><path d="M0 0"/><rect x="0" y="0" width="1" height="1"/><circle r="1" cx="0" cy="0"/><line x1="0" y1="0" x2="1" y2="1"/><polyline points="0,0 1,1"/><polygon points="0,0 1,1 2,0"/><text x="1" y="1"><tspan>a</tspan></text></g>',
    );
    for (const tag of ["defs", "g", "path", "rect", "circle", "line", "polyline", "polygon", "text", "tspan"]) {
      expect(out).toContain(`<${tag}`);
    }
  });

  it("drops elements from another namespace even when they are named like drawing elements", () => {
    const out = new XMLSerializer().serializeToString(
      prepareSvg('<svg xmlns="http://www.w3.org/2000/svg"><g xmlns="http://www.w3.org/1999/xhtml"><b>x</b></g></svg>')!.svg,
    );
    expect(out).not.toContain("xhtml");
  });
});

describe("boxes", () => {
  it("reads a cell's box from its transform and size", () => {
    const p = prepareSvg(SVG)!;
    expect(cellBox(p.cells.get("$add$1")!)).toEqual({ x: 40.5, y: 20, w: 25, h: 25 });
    expect(cellBox(document.createElement("g"))).toBeNull();
  });

  it("finds the wires of a net, also when split into parts, and their box", () => {
    const p = prepareSvg(SVG)!;
    expect(wiresOfNet(p, [2, 3, 4])).toHaveLength(2);
    expect(wiresOfNet(p, [2])).toHaveLength(0);
    expect(wiresBox(wiresOfNet(p, [2, 3]))).toEqual({ x: 10, y: 5, w: 20, h: 45 });
    expect(wiresBox([])).toBeNull();
  });
});

describe("pan and zoom", () => {
  it("keeps the point under the cursor fixed while zooming", () => {
    const v = { x: 30, y: 10, k: 1 };
    const z = zoomAt(v, 2, 100, 80);
    // The drawing point under (100, 80) before and after.
    const before = [(100 - v.x) / v.k, (80 - v.y) / v.k];
    const after = [(100 - z.x) / z.k, (80 - z.y) / z.k];
    expect(after[0]).toBeCloseTo(before[0]!);
    expect(after[1]).toBeCloseTo(before[1]!);
    expect(z.k).toBe(2);
  });

  it("a pinch (ctrl+wheel) zooms at the pointer; a swipe or a mouse wheel pans; shift+wheel pans sideways", () => {
    const v = { x: 10, y: 20, k: 1 };
    const pinch = wheelView(v, { deltaX: 0, deltaY: -10, ctrlKey: true, shiftKey: false }, 50, 50);
    expect(pinch.k).toBeGreaterThan(1);
    expect((50 - pinch.x) / pinch.k).toBeCloseTo((50 - v.x) / v.k);
    expect(wheelView(v, { deltaX: 5, deltaY: 30, ctrlKey: false, shiftKey: false }, 0, 0)).toEqual({ x: 5, y: -10, k: 1 });
    expect(wheelView(v, { deltaX: 0, deltaY: 30, ctrlKey: false, shiftKey: true }, 0, 0)).toEqual({ x: -20, y: 20, k: 1 });
  });

  it("clamps the zoom", () => {
    expect(zoomAt({ x: 0, y: 0, k: 1 }, 1000, 0, 0).k).toBe(MAX_ZOOM);
    expect(zoomAt({ x: 0, y: 0, k: 1 }, 1e-9, 0, 0).k).toBe(MIN_ZOOM);
  });

  it("fits a drawing into the viewport, centred, and never blows a small one up too far", () => {
    const big = fitView({ w: 2000, h: 1000 }, { w: 1000, h: 500 }, 0);
    expect(big).toEqual({ k: 0.5, x: 0, y: 0 });
    const small = fitView({ w: 100, h: 50 }, { w: 1000, h: 500 }, 0);
    expect(small.k).toBe(1.5);
    expect(small.x).toBe((1000 - 150) / 2);
    expect(fitView({ w: 0, h: 0 }, { w: 10, h: 10 })).toEqual({ x: 0, y: 0, k: 1 });
  });

  it("centres a box without zooming out", () => {
    const v = centerOn({ x: 0, y: 0, k: 0.3 }, { x: 100, y: 50, w: 20, h: 10 }, { w: 400, h: 200 });
    expect(v.k).toBe(1);
    expect(110 * v.k + v.x).toBeCloseTo(200);
    expect(55 * v.k + v.y).toBeCloseTo(100);
    expect(centerOn({ x: 0, y: 0, k: 3 }, { x: 0, y: 0, w: 1, h: 1 }, { w: 10, h: 10 }).k).toBe(3);
  });
});
