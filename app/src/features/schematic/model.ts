// Pure logic of the schematic viewer: names, the size guard, the hierarchy, the netlist handed to
// netlistsvg, and the two directions of cross-probing (cell to source, source line to cells).
// No React, no DOM, no Monaco: this file is unit tested directly.

import { pathKey, resolveAgainst } from "../../core/paths.ts";
import type { CellInfo, ModuleInfo, PortInfo, SchematicData, SchematicIndex, SrcRef, YosysNetlist } from "./types.ts";

// ---- the size guard -----------------------------------------------------------------------

/**
 * A module with at most this many cells is drawn without asking. Layout time grows faster than
 * the cell count: measured with elkjs on a chain of gates, about 1 s for 85 cells, 3 s for 165 and
 * 7 s for 245.
 */
export const AUTO_RENDER_LIMIT = 150;
/** Above this a module is never drawn flat (the layout would take minutes); drill into its children. */
export const HARD_RENDER_LIMIT = 600;

export type Guard =
  | { kind: "render"; cells: number }
  /** Too big to draw without asking; the user may force it. */
  | { kind: "confirm"; cells: number }
  /** Too big to draw at all. */
  | { kind: "refuse"; cells: number }
  /** Nothing inside (an unresolved module or a black box). */
  | { kind: "empty"; cells: number };

export function guardModule(m: ModuleInfo, forced: boolean): Guard {
  const cells = m.cells.length;
  if (m.blackbox || (cells === 0 && m.ports.length === 0)) return { kind: "empty", cells };
  if (cells > HARD_RENDER_LIMIT) return { kind: "refuse", cells };
  if (cells > AUTO_RENDER_LIMIT && !forced) return { kind: "confirm", cells };
  return { kind: "render", cells };
}

// ---- names --------------------------------------------------------------------------------

/**
 * A readable module name. Yosys names a parametrised module
 * `$paramod\counter\WIDTH=s32'00000000000000000000000000001000`; this gives `counter (WIDTH=8)`.
 * Other names come back unchanged, without a leading backslash.
 */
export function displayModuleName(name: string): string {
  const m = /^\$(?:paramod|abstract)(?:\$[0-9a-fA-F]+)?\\(.+)$/.exec(name);
  if (!m) return name.replace(/^\\/, "");
  const parts = m[1]!.split("\\");
  const base = parts[0]!;
  const params = parts.slice(1).map((p) => {
    const eq = p.indexOf("=");
    if (eq < 0) return p;
    const value = p.slice(eq + 1);
    const bits = /^s?\d+'([01]+)$/.exec(value);
    // Parameters are at most a few hundred bits; BigInt keeps wide ones exact.
    return `${p.slice(0, eq)}=${bits ? BigInt("0b" + bits[1]!).toString() : value}`;
  });
  return params.length > 0 ? `${base} (${params.join(", ")})` : base;
}

export function findModule(index: SchematicIndex, name: string): ModuleInfo | undefined {
  return index.modules.find((m) => m.name === name);
}

/** The module to show first: the design's top, else the first module. */
export function defaultModule(index: SchematicIndex): string | null {
  return index.top ?? index.modules[0]?.name ?? null;
}

/** Yosys' own temporaries (`$procmux$3`) are not names the user wrote. */
export const isGeneratedName = (name: string) => name.startsWith("$");

// ---- hierarchy ----------------------------------------------------------------------------

export interface HierNode {
  /** Module name (as in the index). */
  module: string;
  /** Instance name inside the parent; null for the root. */
  instance: string | null;
  cells: number;
  children: HierNode[];
  /** The module instantiates itself, directly or not: the tree stops here. */
  cyclic: boolean;
}

/** The instance tree below `root`. Each instance is one node; recursion is cut at a cycle. */
export function hierarchy(index: SchematicIndex, root: string): HierNode | null {
  const byName = new Map(index.modules.map((m) => [m.name, m]));
  const build = (name: string, instance: string | null, path: string[]): HierNode | null => {
    const m = byName.get(name);
    if (!m) return null;
    const cyclic = path.includes(name);
    const children: HierNode[] = [];
    if (!cyclic) {
      for (const c of m.cells) {
        if (!c.instance_of) continue;
        const child = build(c.instance_of, c.name, [...path, name]);
        if (child) children.push(child);
      }
    }
    return { module: name, instance, cells: m.cells.length, children, cyclic };
  };
  return build(root, null, []);
}

/**
 * The modules from `from` down to `to`, following instances (breadth first, so the shortest
 * chain), both ends included. Null when `to` is not below `from`.
 */
export function modulePath(index: SchematicIndex, from: string, to: string): string[] | null {
  const byName = new Map(index.modules.map((m) => [m.name, m]));
  const seen = new Set([from]);
  const queue: string[][] = [[from]];
  for (let chain = queue.shift(); chain; chain = queue.shift()) {
    const last = chain[chain.length - 1]!;
    if (last === to) return chain;
    for (const c of byName.get(last)?.cells ?? []) {
      if (c.instance_of && !seen.has(c.instance_of)) {
        seen.add(c.instance_of);
        queue.push([...chain, c.instance_of]);
      }
    }
  }
  return null;
}

/** Cells of the node and everything below it. */
export function totalCells(node: HierNode): number {
  return node.cells + node.children.reduce((n, c) => n + totalCells(c), 0);
}

// ---- the netlist for netlistsvg -----------------------------------------------------------

/**
 * A netlist holding only `moduleName`, marked as the top module (netlistsvg draws the module with
 * `attributes.top`, else the first). Instances get the readable module name as their type so the
 * generic symbol is labelled `counter (WIDTH=8)` instead of `$paramod\counter\WIDTH=s32'...`.
 * The input is not modified.
 */
export function moduleNetlist(data: SchematicData, moduleName: string): YosysNetlist {
  const mod = data.netlist.modules[moduleName];
  if (!mod) throw new Error(`module ${moduleName} is not in the netlist`);
  const instances = new Set(data.index.modules.map((m) => m.name));
  const cells = Object.fromEntries(
    Object.entries(mod.cells ?? {}).map(([name, cell]) => [name, instances.has(cell.type) ? { ...cell, type: displayModuleName(cell.type) } : cell]),
  );
  return {
    ...(data.netlist.creator ? { creator: data.netlist.creator } : {}),
    modules: { [moduleName]: { ...mod, cells, attributes: { ...mod.attributes, top: "00000000000000000000000000000001" } } },
  };
}

// ---- cross-probing ------------------------------------------------------------------------

/** Where a cell's or port's source is, absolute against the project root. */
export interface SourcePlace {
  path: string;
  line: number;
  column: number;
}

export function placeOf(root: string, ref: SrcRef): SourcePlace {
  return { path: resolveAgainst(root, ref.file), line: ref.line, column: ref.column };
}

/** The cell or port that the SVG element `cell_<name>` stands for. */
export function lookupItem(m: ModuleInfo, name: string): CellInfo | PortInfo | undefined {
  return m.cells.find((c) => c.name === name) ?? m.ports.find((p) => p.name === name);
}

/** The first source location of a cell or port, or undefined (constants, Yosys temporaries). */
export function sourceOf(m: ModuleInfo, name: string): SrcRef | undefined {
  return lookupItem(m, name)?.src[0];
}

/**
 * The cells and ports a source line created, best effort. Yosys gives every cell the range of
 * the construct it came from, and ranges nest (a `$mux` covers its whole `if`). Rule: the items
 * with a range that *starts* on `line` win (an assignment line gives its adder); when none does,
 * the items with the smallest range that still contains the line. `sameFile` says whether a
 * `src` file name is the file the line is in.
 */
export function itemsAtLine(m: ModuleInfo, line: number, sameFile: (file: string) => boolean): string[] {
  const starting: string[] = [];
  const containing: Array<{ name: string; span: number }> = [];
  for (const item of [...m.cells, ...m.ports]) {
    const refs = item.src.filter((r) => sameFile(r.file) && r.line <= line && line <= r.end_line);
    if (refs.length === 0) continue;
    if (refs.some((r) => r.line === line)) starting.push(item.name);
    else containing.push({ name: item.name, span: Math.min(...refs.map((r) => r.end_line - r.line)) });
  }
  if (starting.length > 0) return starting;
  const best = Math.min(...containing.map((c) => c.span));
  return containing.filter((c) => c.span === best).map((c) => c.name);
}

/** `sameFile` for `itemsAtLine`: compares a `src` file name with the absolute path of an editor file. */
export function fileMatcher(root: string, editorPath: string): (file: string) => boolean {
  const key = pathKey(editorPath);
  return (file) => pathKey(resolveAgainst(root, file)) === key;
}

// ---- search -------------------------------------------------------------------------------

export interface SearchHit {
  kind: "cell" | "port" | "net";
  /** Name in the netlist (the key for selecting it). */
  name: string;
  /** Extra text: the cell type or the port direction and width. */
  detail: string;
}

/** Cells (by name or type), ports and named nets whose text contains `query`, case-insensitively. */
export function searchModule(m: ModuleInfo, query: string, limit = 40): SearchHit[] {
  const q = query.trim().toLowerCase();
  if (q === "") return [];
  const hits: SearchHit[] = [];
  const portNames = new Set(m.ports.map((p) => p.name));
  for (const p of m.ports) {
    if (p.name.toLowerCase().includes(q)) hits.push({ kind: "port", name: p.name, detail: `${p.direction} [${p.width}]` });
  }
  for (const n of m.nets) {
    if (!portNames.has(n.name) && n.name.toLowerCase().includes(q)) hits.push({ kind: "net", name: n.name, detail: `net, ${n.bits.length} bit${n.bits.length === 1 ? "" : "s"}` });
  }
  for (const c of m.cells) {
    const type = c.instance_of ? displayModuleName(c.instance_of) : c.type;
    if (c.name.toLowerCase().includes(q) || type.toLowerCase().includes(q)) hits.push({ kind: "cell", name: c.name, detail: type });
  }
  return hits.slice(0, limit);
}
