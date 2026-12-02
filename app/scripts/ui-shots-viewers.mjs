// Screenshots of the viewer views (U5a): headless Edge over the DevTools protocol against `vite`.
// No Tauri backend and no OS dialog: the app's own modules are imported in the page and its bridges
// are swapped for fakes that return the repo's test fixtures. Dark theme, 1360x860.
//
//   node scripts/ui-shots-viewers.mjs --out ../docs/ui/u5a [--port 5199] [--cdp 9333] [--profile <dir>]
//
// It starts vite and Edge itself and stops both at the end (by pid, process tree).

import { spawn, execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync, rmSync } from "node:fs";
import { resolve } from "node:path";

const arg = (name, def) => {
  const i = process.argv.indexOf(`--${name}`);
  return i > 0 ? process.argv[i + 1] : def;
};
const out = resolve(arg("out", "../docs/ui/u5a"));
const port = Number(arg("port", "5199"));
const cdpPort = Number(arg("cdp", "9333"));
const profile = resolve(arg("profile", "F:/IndieSilicon-downloads/tmp/u5a-edge-profile"));
const edge = arg("edge", "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe");
mkdirSync(out, { recursive: true });

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const kill = (child) => {
  try {
    execFileSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { stdio: "ignore" });
  } catch {
    /* already gone */
  }
};

const vite = spawn(process.execPath, ["node_modules/vite/bin/vite.js", "--port", String(port), "--strictPort", "--host", "127.0.0.1"], { stdio: "ignore" });
const browser = spawn(edge, ["--headless=new", `--remote-debugging-port=${cdpPort}`, `--user-data-dir=${profile}`, "--window-size=1360,860", "--force-device-scale-factor=1", "--no-first-run", "about:blank"], { stdio: "ignore" });

async function until(fn, what, ms = 60000) {
  const end = Date.now() + ms;
  for (;;) {
    try {
      const v = await fn();
      if (v) return v;
    } catch {
      /* not yet */
    }
    if (Date.now() > end) throw new Error(`timeout: ${what}`);
    await sleep(300);
  }
}

let ws;
let nextId = 1;
const pending = new Map();
const send = (method, params = {}) =>
  new Promise((res, rej) => {
    const id = nextId++;
    pending.set(id, { res, rej });
    ws.send(JSON.stringify({ id, method, params }));
  });

/** Evaluates `code` (an async function body) in the page; its return value comes back as JSON. */
async function page(code) {
  const r = await send("Runtime.evaluate", { expression: `(async () => { ${code} })()`, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(`page: ${r.exceptionDetails.exception?.description ?? r.exceptionDetails.text}`);
  return r.result.value;
}

async function shot(name) {
  await sleep(700);
  const r = await send("Page.captureScreenshot", { format: "png" });
  writeFileSync(resolve(out, `${name}.png`), Buffer.from(r.data, "base64"));
  console.log("wrote", name);
}

try {
  await until(async () => (await fetch(`http://127.0.0.1:${port}/`)).ok, "vite");
  const target = await until(async () => (await (await fetch(`http://127.0.0.1:${cdpPort}/json/list`)).json()).find((t) => t.type === "page"), "edge");
  ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((r) => (ws.onopen = r));
  ws.onmessage = (m) => {
    const d = JSON.parse(m.data);
    const p = d.id && pending.get(d.id);
    if (p) {
      pending.delete(d.id);
      d.error ? p.rej(new Error(d.error.message)) : p.res(d.result);
    }
  };
  await send("Page.enable");
  await send("Emulation.setDeviceMetricsOverride", { width: 1360, height: 860, deviceScaleFactor: 1, mobile: false });
  await send("Page.navigate", { url: `http://127.0.0.1:${port}/` });
  await until(() => page(`return !!document.querySelector(".shell")`), "app shell");
  await page(`document.documentElement.dataset.theme = "dark"`);

  // The project every scene uses. The imports are the app's own module instances (same URLs).
  const prelude = `
    const m = (p) => import(p);
    const { projectStore } = await m("/src/features/project/api.ts");
    projectStore.set({ info: { name: "demo_counter", root: "/proj", top: "counter", backends: [] }, tree: [], loading: false, error: null });
    const { setStage } = await m("/src/core/layout.ts");
    const { tabsStore, openTab } = await m("/src/core/tabs.ts");
    const closeAll = () => tabsStore.set({ tabs: [], activeId: null, dirty: {} });
    const fx = async (p) => (await m(p)).default;
  `;
  const run = (code) => page(prelude + code);

  // ---- waveform ----
  await run(`
    setStage("verify"); closeAll();
    const { setWaveformBridge } = await m("/src/features/waveform/bridge.ts");
    setWaveformBridge({ viewerAvailable: async () => false, open: async () => { throw new Error("no"); }, findSignals: async () => [], urlFor: () => "" });
    openTab({ id: "waveform:a", kind: "waveform", title: "waves.vcd", params: { path: "/proj/runs/sim/1/waves.vcd" } });
  `);
  await shot("01-waveform-not-installed");
  await run(`
    closeAll();
    const { setWaveformBridge } = await m("/src/features/waveform/bridge.ts");
    setWaveformBridge({ viewerAvailable: async () => true, open: async () => ({ token: "w1", name: "waves.vcd", rel: "runs/sim/1/waves.vcd", size: 10, format: "vcd", timescale: "1ps" }), findSignals: async () => [], urlFor: () => "" });
    openTab({ id: "waveform:b", kind: "waveform", title: "waves.vcd", params: { path: "/proj/runs/sim/1/waves.vcd" } });
  `);
  await shot("02-waveform-toolbar-loading");
  await run(`
    closeAll();
    openTab({ id: "waveform:c", kind: "waveform", title: "Waveform", params: {} });
  `);
  await shot("03-waveform-empty");

  // ---- schematic ----
  await run(`
    setStage("synthesize"); closeAll();
    const { setSchematicBridge } = await m("/src/features/schematic/bridge.ts");
    const { parseGenerated } = await m("/src/features/schematic/parse.ts");
    const gen = await fx("/src/features/schematic/fixtures/generated.json");
    setSchematicBridge({ generate: async () => parseGenerated(gen), cancel: async () => true });
    const api = await m("/src/features/schematic/api.ts");
    api.resetSchematic();
    openTab({ id: api.SCHEMATIC_TAB_ID, kind: api.SCHEMATIC_TAB_KIND, title: "Schematic" });
  `);
  await shot("04-schematic-empty");
  await run(`
    const api = await m("/src/features/schematic/api.ts");
    await api.generateSchematic();
  `);
  await sleep(5000);
  await run(`
    const api = await m("/src/features/schematic/api.ts");
    const mod = api.currentModule(api.schematicStore.get());
    const cell = mod.cells.find((c) => c.type && c.type.startsWith("$")) ?? mod.cells[0];
    api.schematicStore.set((s) => ({ ...s, selected: { kind: "cell", name: cell.name } }));
  `);
  await shot("05-schematic-drawing");
  await run(`
    const api = await m("/src/features/schematic/api.ts");
    document.querySelector('input[aria-label="Find cell or net"]').focus();
    const el = document.querySelector('input[aria-label="Find cell or net"]');
    const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
    set.call(el, "count"); el.dispatchEvent(new Event("input", { bubbles: true }));
  `);
  await shot("06-schematic-search");
  await run(`
    const { setSchematicBridge } = await m("/src/features/schematic/bridge.ts");
    setSchematicBridge({ generate: async () => { throw new Error("yosys not found. Install it or run indie setup."); }, cancel: async () => true });
    const api = await m("/src/features/schematic/api.ts");
    api.resetSchematic();
    await api.generateSchematic();
  `);
  await shot("07-schematic-error");

  // ---- flow ----
  const flowSetup = `
    const fb = await m("/src/features/flow/bridge.ts");
    const fp = await m("/src/features/flow/parse.ts");
    const fm = await m("/src/features/flow/model.ts");
    const fa = await m("/src/features/flow/api.ts");
    const started = (await fx("/src/features/flow/fixtures/events_ok.json")).map(fp.parseEventPayload)[0].event;
    const info = { ...fp.parseInfo(await fx("/src/features/flow/fixtures/info_learning.json")), steps: started.steps };
    const evs = (await fx("/src/features/flow/fixtures/events_fail.json")).map(fp.parseEventPayload).map((p) => p.event);
    fb.setFlowBridge({
      steps: async () => info, run: async () => ({}), cancel: async () => true, onEvent: async () => () => undefined,
      runs: async () => fp.parseRuns(await fx("/src/features/flow/fixtures/runs.json")),
      diff: async () => fp.parseDiff(await fx("/src/features/flow/fixtures/diff.json")),
    });
  `;
  await run(`
    ${flowSetup}
    setStage("implement"); closeAll(); fa.resetFlow();
    fa.openFlow();
    await new Promise((r) => setTimeout(r, 1200));
    fa.flowStore.set((s) => ({ ...s, model: fm.applyEvents(fm.startRun(s.model, { from: null, to: null, skip: [] }), evs) }));
    fa.selectStep("OpenROAD.CTS");
  `);
  await shot("08-flow-graph-learning-failed");
  await run(`
    const n = document.querySelector('[data-testid="step-OpenROAD.GlobalPlacement"]');
    const r = n.getBoundingClientRect();
    n.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: r.left + 40, clientY: r.top + 30 }));
  `);
  await shot("09-flow-context-menu");
  await run(`
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    [...document.querySelectorAll("button")].find((b) => b.textContent.trim() === "View log tail")?.click();
  `);
  await shot("10-flow-step-log-dialog");
  await run(`
    document.querySelector('.ui-dialog [role="dialog"], [role="dialog"]')?.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    const { pickRun, runRef } = await m("/src/features/flow/api.ts");
    const hist = (await m("/src/features/flow/api.ts")).flowStore.get().history;
    for (const r of hist.slice(0, 2)) await pickRun(runRef(r));
  `);
  await shot("11-flow-history-diff");
  await run(`
    ${flowSetup}
    fa.resetFlow(); closeAll();
    fb.setFlowBridge({ ...{ steps: async () => ({ ...info, steps: [] }), run: async () => ({}), cancel: async () => true, onEvent: async () => () => undefined, runs: async () => [], diff: async () => null } });
    fa.openFlow();
  `);
  await shot("12-flow-no-steps");

  // ---- flow config ----
  await run(`
    const cb = await m("/src/features/flow-config/bridge.ts");
    const cp = await m("/src/features/flow-config/parse.ts");
    const ca = await m("/src/features/flow-config/api.ts");
    const ipc = await m("/src/ipc/index.ts");
    const vars = cp.parseInfo(structuredClone(await fx("/src/features/flow-config/fixtures/info.json")));
    let text = '# kept comment\\nFP_CORE_UTIL = 40\\n';
    ipc.setApi({ readFile: async () => text, writeFile: async (_p, t) => { text = t; } });
    cb.setConfigBridge({
      vars: async () => vars,
      check: async (_e, t) => ({ text: t, config: { FP_CORE_UTIL: 40 }, issues: [], invalidation: null }),
      edit: async (_e, t, set) => ({ text: t, config: { FP_CORE_UTIL: 40, ...set }, issues: [], invalidation: { from: vars.steps[3], rerun: vars.steps.length - 3, total: vars.steps.length, caused_by: Object.keys(set)[0] } }),
    });
    setStage("implement"); closeAll(); ca.resetConfig();
    ca.openFlowConfig();
    await new Promise((r) => setTimeout(r, 1000));
    ca.setValue("PL_TARGET_DENSITY_PCT", 60);
  `);
  await shot("13-flow-config-form");
  await run(`
    const ca = await m("/src/features/flow-config/api.ts");
    [...document.querySelectorAll('[role="tab"]')].find((t) => t.textContent === "Raw")?.click();
  `);
  await shot("14-flow-config-raw");

  // ---- layout ----
  await run(`
    ${flowSetup}
    const lb = await m("/src/features/layout/bridge.ts");
    const la = await m("/src/features/layout/api.ts");
    lb.setLayoutBridge({ ...lb.layoutBridge, thumbnail: async () => { throw new Error("KLayout is not installed"); } });
    setStage("implement"); closeAll();
    la.openLayoutTab();
    await new Promise((r) => setTimeout(r, 800));
    la.layoutStore.set((s) => ({ ...s, open: true, selection: { count: 1, cell: "counter", layer: "67/20", layer_name: "met1.pin", area: [0, 0, 1, 1], instance: "_128_", master: "sky130_fd_sc_hd__dfxtp_1", source: null } }));
  `);
  await shot("15-layout");

  // ---- trace panel ----
  await run(`
    const ta = await m("/src/features/crossprobe/trace.ts");
    const tp = await m("/src/features/crossprobe/parse.ts");
    const sa = await m("/src/features/crossprobe/session.ts");
    const { showBottomPanel, layoutStore } = await m("/src/core/layout.ts");
    setStage("design"); closeAll();
    showBottomPanel("crossprobe");
    layoutStore.set((s) => ({ ...s, bottomOpen: true, bottomHeight: 300 }));
  `);
  await shot("16-trace-empty");
  await run(`
    const ta = await m("/src/features/crossprobe/trace.ts");
    const tp = await m("/src/features/crossprobe/parse.ts");
    const sa = await m("/src/features/crossprobe/session.ts");
    const status = tp.parseStatus(await fx("/src/features/crossprobe/fixtures/status.json"));
    sa.indexStore.set((s) => ({ ...s, phase: "ready", status }));
    const conn = tp.parseConnections(await fx("/src/features/crossprobe/fixtures/connections_q.json"));
    ta.traceStore.set((s) => ({ ...s, connections: conn, focus: "drivers", error: null, loading: false }));
  `);
  await shot("17-trace-drivers");
  console.log("done");
} finally {
  ws?.close();
  kill(browser);
  kill(vite);
  await sleep(1500);
  try {
    rmSync(profile, { recursive: true, force: true });
  } catch {
    /* best effort */
  }
}
