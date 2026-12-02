// Draws a Yosys netlist as SVG with netlistsvg (MIT) and its layout engine elkjs (EPL-1.0).
//
// netlistsvg's own entry point (`built/index.js`) constructs `new ELK()` from `require("elkjs")`,
// which resolves to the Node build of elkjs and swallows layout errors, so it cannot be bundled
// for the browser as is. Its other modules are plain CommonJS without Node dependencies, so this
// file repeats the ten lines of `render()` on top of them, with the browser build of elkjs
// and with errors that reach the caller. The layout runs in a Web Worker (`elk-worker.min.js`)
// so the window stays responsive: a few hundred cells take seconds. Where no worker starts (jsdom
// in the tests, a webview that refuses it) it falls back to elkjs' in-thread build
// (`elk.bundled.js`). Everything is loaded on first use, so the layout code stays out of the
// start-up bundle.

import type { YosysNetlist } from "./types.ts";

interface Engine {
  skinText: string;
  FlatModule: typeof import("netlistsvg/built/FlatModule.js").FlatModule;
  Skin: typeof import("netlistsvg/built/Skin.js").default;
  buildElkGraph: typeof import("netlistsvg/built/elkGraph.js").buildElkGraph;
  drawModule: typeof import("netlistsvg/built/drawModule.js").default;
  parseXml: typeof import("onml").p;
  elk: Layout;
}

interface Layout {
  layout(graph: unknown, options?: { layoutOptions?: Record<string, string> }): Promise<unknown>;
}

/** How long a worker gets to answer its first message before it is written off. */
const WORKER_START_MS = 4000;

async function inThreadLayout(): Promise<Layout> {
  const mod = await import("elkjs/lib/elk.bundled.js");
  const ELK = defaultOf<new () => Layout>(mod);
  return new ELK();
}

/** elkjs in a Web Worker, or the in-thread build when the worker cannot be started. */
async function createLayout(): Promise<Layout> {
  if (typeof Worker !== "undefined") {
    try {
      // The worker script is a classic (non-module) script from GWT, so it is served as a plain
      // asset (`?url`) and started with `new Worker(url)`, not bundled as a module worker.
      const [api, workerUrl] = await Promise.all([import("elkjs/lib/elk-api.js"), import("elkjs/lib/elk-worker.min.js?url")]);
      const ELK = defaultOf<typeof api.default>(api);
      const elk = new ELK({ workerUrl: workerUrl.default });
      let timer: ReturnType<typeof setTimeout> | undefined;
      const silent = new Promise<never>((_, reject) => {
        timer = setTimeout(() => reject(new Error("the layout worker did not answer")), WORKER_START_MS);
      });
      await Promise.race([elk.knownLayoutAlgorithms(), silent]).finally(() => clearTimeout(timer));
      return elk;
    } catch (e) {
      console.warn("Schematic layout: no web worker, laying out in the page.", e);
    }
  }
  return inThreadLayout();
}

/** CommonJS modules reach the bundle as the namespace or under `default`, depending on the tool. */
function named<T>(mod: unknown, key: string): T {
  const m = mod as Record<string, unknown> & { default?: Record<string, unknown> };
  const v = m[key] ?? m.default?.[key];
  if (v === undefined) throw new Error(`netlistsvg: module has no export ${key}`);
  return v as T;
}

/** `exports.default = X` of a CommonJS module. */
function defaultOf<T>(mod: unknown): T {
  const d = (mod as { default?: unknown }).default;
  const inner = (d as { default?: unknown } | undefined)?.default;
  return (inner ?? d) as T;
}

let enginePromise: Promise<Engine> | null = null;

function loadEngine(): Promise<Engine> {
  enginePromise ??= (async () => {
    const [skin, flat, skinMod, graph, draw, onml, elk] = await Promise.all([
      import("netlistsvg/lib/default.svg?raw"),
      import("netlistsvg/built/FlatModule.js"),
      import("netlistsvg/built/Skin.js"),
      import("netlistsvg/built/elkGraph.js"),
      import("netlistsvg/built/drawModule.js"),
      import("onml"),
      createLayout(),
    ]);
    return {
      skinText: skin.default,
      FlatModule: named(flat, "FlatModule"),
      Skin: defaultOf(skinMod),
      buildElkGraph: named(graph, "buildElkGraph"),
      drawModule: defaultOf(draw),
      parseXml: named(onml, "p"),
      elk,
    };
  })();
  // A failed load (for example a missing file) must not be remembered forever.
  enginePromise.catch(() => (enginePromise = null));
  return enginePromise;
}

// netlistsvg keeps the skin and the wire names in module-level variables, so two renders must
// not overlap.
let queue: Promise<unknown> = Promise.resolve();

/** The SVG text of a netlist holding one top module (see `moduleNetlist`). */
export function renderNetlistSvg(netlist: YosysNetlist): Promise<string> {
  const job = queue.then(() => draw(netlist));
  queue = job.catch(() => undefined);
  return job;
}

async function draw(netlist: YosysNetlist): Promise<string> {
  const e = await loadEngine();
  e.Skin.skin = e.parseXml(e.skinText);
  const props = e.Skin.getProperties();
  const flat = new e.FlatModule(netlist);
  if (props.constants !== false) flat.addConstants();
  if (props.splitsAndJoins !== false) flat.addSplitsJoins();
  flat.createWires();
  const graph = e.buildElkGraph(flat);
  const laidOut = await e.elk.layout(graph, { layoutOptions: props.layoutEngine });
  return e.drawModule(laidOut, flat);
}
