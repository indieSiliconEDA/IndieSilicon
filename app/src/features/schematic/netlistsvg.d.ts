// Types for the parts of netlistsvg 1.0.2 (MIT) and elkjs 0.3.0 (EPL-1.0) that render.ts uses.
// The packages ship no declarations for these compiled files. This file has no imports or
// exports, so it declares ambient modules.

declare module "netlistsvg/built/FlatModule.js" {
  export class FlatModule {
    constructor(netlist: unknown);
    addConstants(): void;
    addSplitsJoins(): void;
    createWires(): void;
  }
}

declare module "netlistsvg/built/Skin.js" {
  interface SkinProperties {
    constants?: boolean;
    splitsAndJoins?: boolean;
    layoutEngine: Record<string, string>;
  }
  const Skin: { skin: unknown; getProperties(): SkinProperties };
  export default Skin;
}

declare module "netlistsvg/built/elkGraph.js" {
  export function buildElkGraph(module: unknown): unknown;
}

declare module "netlistsvg/built/drawModule.js" {
  /** Returns the SVG text. */
  export default function drawModule(layout: unknown, module: unknown): string;
}

declare module "onml" {
  /** Parses XML text into onml's array form. */
  export function p(xml: string): unknown;
}

declare module "elkjs/lib/elk-api.js" {
  export default class ELK {
    constructor(options: { workerUrl: string });
    layout(graph: unknown, options?: { layoutOptions?: Record<string, string> }): Promise<unknown>;
    knownLayoutAlgorithms(): Promise<unknown>;
  }
}

declare module "elkjs/lib/elk.bundled.js" {
  export default class ELK {
    constructor(options?: Record<string, unknown>);
    layout(graph: unknown, options?: { layoutOptions?: Record<string, string> }): Promise<unknown>;
  }
}
