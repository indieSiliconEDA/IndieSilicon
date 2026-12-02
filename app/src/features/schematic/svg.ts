// Turns netlistsvg's SVG text into a DOM subtree the viewer can mount, and finds things in it:
// the element of a cell (`<g id="cell_<name>">`), the wires of a net (`class="net_5,6,7"`) and
// the box of either, in the SVG's own coordinates.

/** A rectangle in SVG user units. */
export interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface PreparedSvg {
  svg: SVGSVGElement;
  /** Size of the drawing (the root's width and height). */
  width: number;
  height: number;
  /** Cell and port groups by netlist name. */
  cells: Map<string, SVGGElement>;
  /** Wire elements with the Yosys bit ids they carry. */
  wires: Array<{ el: Element; bits: Set<number> }>;
}

const SVG_NS = "http://www.w3.org/2000/svg";
const NET_CLASS = /(?:^|\s)net_([^\s]*)/;

/** Elements netlistsvg draws with. Everything else (script, foreignObject, a, use, image, animate, set, style, ...) is removed with its children. */
const ELEMENTS = new Set(["svg", "g", "path", "rect", "circle", "ellipse", "line", "polyline", "polygon", "text", "tspan", "defs"]);

/** Attributes kept (compared in lower case); the rest, including every `on*`, `href`, `style` and unknown namespace, is removed. */
const ATTRIBUTES = new Set([
  ...["id", "class", "transform", "viewbox", "preserveaspectratio", "xml:space", "xmlns", "xmlns:s", "xmlns:xlink"],
  ...["x", "y", "x1", "y1", "x2", "y2", "cx", "cy", "r", "rx", "ry", "width", "height", "d", "points", "dx", "dy"],
  ...["fill", "stroke", "stroke-width", "stroke-linecap", "stroke-linejoin", "stroke-dasharray", "fill-opacity", "stroke-opacity", "opacity"],
  ...["font-family", "font-size", "font-weight", "font-style", "text-anchor", "dominant-baseline"],
  ...["s:type", "s:width", "s:height", "s:x", "s:y"],
]);

/** A paint that points anywhere but a local `#id` could fetch something. */
const EXTERNAL_PAINT = /url\(\s*['"]?\s*(?!#)/i;

/**
 * Parses and cleans the SVG. The text comes from our own pipeline, but it contains names from the
 * user's design, so only an allowlist of drawing elements and attributes is kept (see `ELEMENTS`
 * and `ATTRIBUTES`): no scripts, foreign objects, links, `use`/`image`, animation, event handlers
 * or external references. The skin's `<style>` is dropped too: the viewer colours the drawing
 * with theme tokens (`schematic.css`). netlistsvg's helper elements (`s:alias`, the pin markers
 * `s:pid`) are removed to keep the DOM small. Returns null when the text is not SVG.
 */
export function prepareSvg(text: string): PreparedSvg | null {
  const doc = new DOMParser().parseFromString(text, "image/svg+xml");
  const root = doc.documentElement;
  if (!root || root.localName !== "svg" || doc.getElementsByTagName("parsererror").length > 0) return null;

  for (const el of [root, ...Array.from(root.querySelectorAll("*"))]) {
    // netlistsvg's own `s:` elements (the alias, the pin markers) are not drawing, so they go too.
    const keep = el.namespaceURI === SVG_NS && ELEMENTS.has(el.localName) && !el.hasAttribute("s:pid");
    if (!keep && el !== root) {
      el.remove();
      continue;
    }
    for (const attr of Array.from(el.attributes)) {
      const name = attr.name.toLowerCase();
      const external = (name === "fill" || name === "stroke") && EXTERNAL_PAINT.test(attr.value);
      if (!ATTRIBUTES.has(name) || external) el.removeAttribute(attr.name);
    }
  }

  const svg = root as unknown as SVGSVGElement;
  const width = Number.parseFloat(svg.getAttribute("width") ?? "") || 0;
  const height = Number.parseFloat(svg.getAttribute("height") ?? "") || 0;

  const cells = new Map<string, SVGGElement>();
  const wires: PreparedSvg["wires"] = [];
  for (const el of Array.from(root.querySelectorAll("*"))) {
    const id = el.getAttribute("id");
    if (el.localName === "g" && id?.startsWith("cell_")) cells.set(id.slice(5), el as SVGGElement);
    const net = NET_CLASS.exec(el.getAttribute("class") ?? "");
    if (net) {
      const bits = new Set(
        net[1]!
          .split(",")
          .filter((b) => /^\d+$/.test(b))
          .map(Number),
      );
      wires.push({ el, bits });
    }
  }
  return { svg, width, height, cells, wires };
}

/**
 * Moves the prepared SVG into `doc` (the page) and returns it. The `cells` and `wires` of
 * `prepared` keep pointing at the same elements, so classes added to them show on screen.
 */
export function adoptSvg(doc: Document, prepared: PreparedSvg): SVGSVGElement {
  return doc.adoptNode(prepared.svg);
}

const TRANSLATE = /translate\(\s*(-?[\d.]+)[\s,]+(-?[\d.]+)\s*\)/;

/** The box of a cell group from its `transform` and `s:width`/`s:height`; null when unknown. */
export function cellBox(g: Element): Box | null {
  const t = TRANSLATE.exec(g.getAttribute("transform") ?? "");
  const w = Number.parseFloat(g.getAttribute("s:width") ?? "");
  const h = Number.parseFloat(g.getAttribute("s:height") ?? "");
  if (!t || Number.isNaN(w) || Number.isNaN(h)) return null;
  return { x: Number(t[1]), y: Number(t[2]), w, h };
}

/** The wire elements that carry only bits of `bits` (a net's bit list), at least one of them. */
export function wiresOfNet(prepared: PreparedSvg, bits: number[]): Element[] {
  const set = new Set(bits);
  return prepared.wires.filter((w) => w.bits.size > 0 && [...w.bits].every((b) => set.has(b))).map((w) => w.el);
}

/** The bounding box of straight wire segments (`<line>`), or null when there are none. */
export function wiresBox(els: Element[]): Box | null {
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const el of els) {
    if (el.localName !== "line") continue;
    const n = (a: string) => Number.parseFloat(el.getAttribute(a) ?? "");
    for (const [x, y] of [
      [n("x1"), n("y1")],
      [n("x2"), n("y2")],
    ] as const) {
      if (Number.isNaN(x) || Number.isNaN(y)) continue;
      minX = Math.min(minX, x);
      minY = Math.min(minY, y);
      maxX = Math.max(maxX, x);
      maxY = Math.max(maxY, y);
    }
  }
  return minX === Infinity ? null : { x: minX, y: minY, w: maxX - minX, h: maxY - minY };
}
