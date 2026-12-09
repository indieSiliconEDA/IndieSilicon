#!/usr/bin/env node
// U6b driver for the real Tauri app (WebView2, Windows). Starts the exe with a remote debugging port, drives it over
// the DevTools protocol only (no OS keystrokes, no OS dialogs): the native folder picker is answered in the page by
// replying to the app's own `plugin:dialog|open` IPC request in the page. Node 24, no packages.
//
//   node scripts/u6b-real-app.mjs cold   [--runs 5]
//   node scripts/u6b-real-app.mjs scale  [--out <dir>]
//   node scripts/u6b-real-app.mjs flow   [--out <dir>]
//   node scripts/u6b-real-app.mjs csp
//   node scripts/u6b-real-app.mjs assistant [--out <dir>]   (Q4: read-only model status of the real Ollama)
//   node scripts/site-shots.mjs ...                          (W10: website gallery, mode "site")
//   common: --exe <indie-app.exe> --port 9333 --parent <dir>

import { execFileSync, spawn } from "node:child_process";
import { cpSync, mkdirSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const argv = process.argv.slice(2);
const mode = argv[0];
const args = Object.fromEntries(
  argv.slice(1).reduce((acc, a, i, all) => (a.startsWith("--") ? [...acc, [a.slice(2), all[i + 1]?.startsWith("--") || all[i + 1] === undefined ? true : all[i + 1]]] : acc), []),
);
const EXE = args.exe ?? "F:\\IndieSilicon-downloads\\target-u6b\\debug\\indie-app.exe";
const PORT = Number(args.port ?? 9333);
const WORK = args.work ?? "F:\\IndieSilicon-downloads\\u6b-work";
const PARENT = args.parent ?? join(WORK, "projects");
const PROFILE = join(WORK, "profile");
const OUT = resolve(args.out ?? join(WORK, "shots"));
const EXTRA_ENV = {}; // site mode: app data, tool path and YoWASP cache on F:
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const log = (...m) => console.log(...m);

let app = null;
function stop() {
  if (!app) return;
  try {
    execFileSync("taskkill", ["/PID", String(app.pid), "/T", "/F"], { stdio: "ignore" });
  } catch {
    // already gone
  }
  app = null;
}
process.on("exit", stop);
process.on("SIGINT", () => process.exit(130));

function launch({ fresh }) {
  if (fresh) {
    rmSync(PROFILE, { recursive: true, force: true });
    rmSync(PARENT, { recursive: true, force: true });
    mkdirSync(PARENT, { recursive: true });
  }
  const t0 = Date.now();
  app = spawn(EXE, [], {
    env: { ...process.env, ...EXTRA_ENV, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}`, WEBVIEW2_USER_DATA_FOLDER: PROFILE },
    stdio: "ignore",
  });
  return t0;
}

async function connect() {
  let url;
  const t = Date.now();
  for (;;) {
    try {
      const pages = await (await fetch(`http://127.0.0.1:${PORT}/json`)).json();
      const p = pages.find((x) => x.type === "page" && x.webSocketDebuggerUrl);
      if (p) {
        url = p.webSocketDebuggerUrl;
        break;
      }
    } catch {
      // not listening yet
    }
    if (Date.now() - t > 60000) throw new Error("no DevTools page within 60 s");
    await sleep(20);
  }
  const ws = new WebSocket(url);
  await new Promise((res, rej) => {
    ws.onopen = res;
    ws.onerror = () => rej(new Error("DevTools socket failed"));
  });
  let nextId = 0;
  const pending = new Map();
  const listeners = [];
  ws.onmessage = (ev) => {
    const m = JSON.parse(ev.data);
    if (m.id && pending.has(m.id)) {
      const p = pending.get(m.id);
      pending.delete(m.id);
      m.error ? p.rej(new Error(m.error.message)) : p.res(m.result);
    } else if (m.method) listeners.forEach((l) => l(m));
  };
  const send = (method, params = {}) =>
    new Promise((res, rej) => {
      const id = ++nextId;
      pending.set(id, { res, rej });
      ws.send(JSON.stringify({ id, method, params }));
    });
  const evaluate = async (expression) => {
    const r = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
    return r.result.value;
  };
  return { ws, send, evaluate, listeners };
}

const FIND = `(name, within) => {
  const root = within ? document.querySelector(within) : document;
  if (!root) return null;
  const sel = 'button, [role=button], [role=tab], [role=menuitem], a, summary, label';
  const visible = (e) => e.getClientRects().length > 0;
  return [...root.querySelectorAll(sel)].find((e) => visible(e) && (e.getAttribute('aria-label') === name || e.title === name || e.textContent.trim() === name || e.textContent.trim().startsWith(name))) ?? null;
}`;

function helpers(c) {
  const clickByName = (name, within) =>
    c.evaluate(`(() => { const e = (${FIND})(${JSON.stringify(name)}, ${JSON.stringify(within ?? null)}); e?.click(); return Boolean(e); })()`);
  const waitFor = async (expr, ms = 8000) => {
    for (let t = 0; t < ms; t += 100) {
      if (await c.evaluate(expr).catch(() => false)) return true;
      await sleep(100);
    }
    return false;
  };
  const shot = async (name) => {
    mkdirSync(OUT, { recursive: true });
    await sleep(500);
    const { data } = await c.send("Page.captureScreenshot", { format: "png" });
    writeFileSync(join(OUT, `${name}.png`), Buffer.from(data, "base64"));
    log("shot", name);
  };
  const setViewport = (w, h, dsf) =>
    c.send("Emulation.setDeviceMetricsOverride", { width: w, height: h, deviceScaleFactor: dsf, mobile: false });
  return { clickByName, waitFor, shot, setViewport };
}

const READY = `(() => { const b = document.querySelector('.stagebar'); const h = document.querySelector('.home'); return Boolean(b && h && b.getClientRects().length && h.getClientRects().length && document.querySelectorAll('.stage-btn').length === 5); })()`;

async function cold() {
  const runs = Number(args.runs ?? 5);
  const rows = [];
  for (let i = 0; i < runs; i++) {
    const t0 = launch({ fresh: i === 0 });
    const c = await connect();
    const tCdp = Date.now() - t0;
    let tReady = null;
    for (;;) {
      if (await c.evaluate(READY).catch(() => false)) {
        tReady = Date.now() - t0;
        break;
      }
      if (Date.now() - t0 > 60000) break;
      await sleep(10);
    }
    // First contentful paint, from the page's own clock (epoch ms of navigation start + paint offset).
    const nav = await c.evaluate(`(() => { const p = performance.getEntriesByType('paint').find((e) => e.name === 'first-contentful-paint'); const n = performance.getEntriesByType('navigation')[0]; return { origin: performance.timeOrigin, fcp: p ? p.startTime : null, dcl: n ? n.domContentLoadedEventEnd : null, load: n ? n.loadEventEnd : null }; })()`);
    const r = {
      run: i + 1,
      fresh_profile: i === 0,
      cdp_ms: tCdp,
      navstart_ms: Math.round(nav.origin - t0),
      fcp_ms: nav.fcp == null ? null : Math.round(nav.origin + nav.fcp - t0),
      dcl_ms: nav.dcl == null ? null : Math.round(nav.origin + nav.dcl - t0),
      ready_ms: tReady,
    };
    log(JSON.stringify(r));
    rows.push(r);
    c.ws.close();
    stop();
    await sleep(1500);
  }
  const warm = rows.slice(1).map((r) => r.ready_ms).sort((a, b) => a - b);
  log("warm ready_ms median", warm[Math.floor(warm.length / 2)], "all", rows.map((r) => r.ready_ms).join(","));
}

// The native folder picker is an OS dialog. The app's own IPC request for `plugin:dialog|open` goes through the page's
// global `fetch` (the read-only `__TAURI_INTERNALS__` cannot be wrapped, `fetch` can), so the request is answered here
// with the folder path and no dialog is ever shown. Nothing is typed anywhere.
async function answerPicker(c, path) {
  await c.evaluate(`(() => {
    if (window.__u6bFetch) { window.__u6bPath = ${JSON.stringify(path)}; return; }
    window.__u6bFetch = true; window.__u6bPath = ${JSON.stringify(path)};
    const orig = window.fetch.bind(window);
    window.fetch = (input, init) => {
      const url = typeof input === 'string' ? input : input.url;
      if (/dialog(%7C|\|)open/i.test(url)) return Promise.resolve(new Response(JSON.stringify(window.__u6bPath), { status: 200, headers: { 'Content-Type': 'application/json', 'Tauri-Response': 'ok' } }));
      return orig(input, init);
    };
  })()`);
}

async function scale() {
  launch({ fresh: true });
  const c = await connect();
  const h = helpers(c);
  await c.send("Page.enable");
  await h.waitFor(READY, 30000);
  await answerPicker(c, PARENT);
  await h.setViewport(1280, 720, 1);
  await h.clickByName("New project");
  await sleep(500);
  await h.clickByName("Choose folder and create");
  const opened = await h.waitFor(`document.body.textContent.includes('is open.')`, 20000);
  log("project opened:", opened);
  if (args.probe) { await h.shot("probe"); return stop(); }
  await sleep(1500);
  const metrics = [];
  const stages = ["Design", "Verify", "Synthesize", "Implement", "Analyze"];
  // [CSS width, CSS height, scale]: a 1280x720 or 1920x1080 window at each Windows scale, and the same physical screens
  // (the CSS viewport shrinks by the scale), plus the configured minimum window (800x500) at 150 %.
  const sizes = [[1280, 720, 1], [1280, 720, 1.25], [1280, 720, 1.5], [1920, 1080, 1], [1920, 1080, 1.25], [1920, 1080, 1.5], [1024, 576, 1.25], [1536, 864, 1.25], [800, 500, 1.5]];
  {
    for (const [cw, ch, dsf] of sizes) {
      const w = cw, hgt = ch;
      await h.setViewport(cw, ch, dsf);
      await sleep(400);
      for (const s of stages) {
        await h.clickByName(s, ".stagebar");
        await sleep(400);
        const tag = `${w}x${hgt}-${Math.round(dsf * 100)}-${s.toLowerCase()}`;
        if (args.only && !tag.includes(args.only)) continue;
        // Audit: controls outside the viewport that no scroll container can reach, clipped chrome, horizontal scrollbars,
        // tiny hit targets (< 24 CSS px, WCAG 2.5.8) among visible controls.
        const m = await c.evaluate(`(() => {
          const vw = innerWidth, vh = innerHeight;
          const out = { docScrollX: document.documentElement.scrollWidth > vw, docScrollY: document.documentElement.scrollHeight > vh, offscreen: [], small: [], clipped: [], hscroll: [] };
          const inScroller = (e) => { for (let p = e.parentElement; p; p = p.parentElement) { const o = getComputedStyle(p); if (/(auto|scroll)/.test(o.overflowY + o.overflowX) && (p.scrollHeight > p.clientHeight || p.scrollWidth > p.clientWidth)) return true; } return false; };
          const label = (e) => e.getAttribute('aria-label') || e.title || e.textContent.trim().slice(0, 28);
          for (const e of document.querySelectorAll('button, [role=tab], a, input, select')) {
            const r = e.getBoundingClientRect();
            if (!r.width || !r.height) continue;
            if ((r.right > vw + 1 || r.bottom > vh + 1 || r.left < -1) && !inScroller(e)) out.offscreen.push(label(e));
            if (r.width < 24 || r.height < 24) { if (!label(e).startsWith('Actions for')) out.small.push(label(e).slice(0, 30) + ' ' + Math.round(r.width) + 'x' + Math.round(r.height)); }
          }
          for (const e of document.querySelectorAll('body *')) {
            const o = getComputedStyle(e);
            if (!e.getClientRects().length) continue;
            if (/(auto|scroll)/.test(o.overflowX) && e.scrollWidth > e.clientWidth + 1) out.hscroll.push(e.className + ' ' + e.scrollWidth + '>' + e.clientWidth);
            if (o.overflow !== 'visible' && o.textOverflow !== 'ellipsis' && e.children.length === 0 && e.textContent.trim() && (e.scrollWidth > e.clientWidth + 1)) out.clipped.push(e.className + ': ' + e.textContent.trim().slice(0, 28));
          }
          return out;
        })()`);
        metrics.push({ tag, ...m });
        await h.shot(tag);
      }
    }
  }
  writeFileSync(join(OUT, "metrics.json"), JSON.stringify(metrics, null, 1));
  const agg = new Map();
  for (const m of metrics) {
    if (m.docScrollX || m.docScrollY) agg.set(`DOC scroll ${m.docScrollX ? "x" : ""}${m.docScrollY ? "y" : ""}`, [m.tag]);
    for (const k of ["offscreen", "clipped", "hscroll", "small"]) for (const v of m[k]) agg.set(k + ": " + v, [...(agg.get(k + ": " + v) ?? []), m.tag.replace(/-[a-z]+$/, "")]);
  }
  for (const [k, v] of agg) log(k, "=>", [...new Set(v)].join(" "));
  c.ws.close();
  stop();
}

// Strict-CSP check in the real app: console errors, CSP violations (event and log), in dark and light, with a project
// open, a simulation run and the Surfer viewer (wasm) loaded. The ELK worker is started the way the schematic does.
const ELK_WORKER = readdirSync(resolve('dist/assets')).find((f) => /^elk-worker.min-.*.js$/.test(f) && statSync(join(resolve('dist/assets'), f)).size > 1e6);
async function csp() {
  launch({ fresh: true });
  const c = await connect();
  const h = helpers(c);
  const msgs = [];
  const note = (m) => msgs.push(m.slice(0, 300));
  c.listeners.push((m) => {
    if (m.method === "Runtime.consoleAPICalled" && ["error", "warning"].includes(m.params.type)) note(`console.${m.params.type}: ${m.params.args.map((a) => a.value ?? a.description).join(" ")}`);
    if (m.method === "Runtime.exceptionThrown") note(`exception: ${m.params.exceptionDetails.text} ${m.params.exceptionDetails.exception?.description ?? ""}`);
    if (m.method === "Log.entryAdded" && ["error", "warning"].includes(m.params.entry.level)) note(`log.${m.params.entry.level}: ${m.params.entry.text} ${m.params.entry.url ?? ""}`);
  });
  await c.send("Runtime.enable");
  await c.send("Log.enable");
  await c.send("Page.enable");
  await h.waitFor(READY, 30000);
  // Reload so the first paint and theme-init.js run with the listeners attached.
  await c.send("Page.reload");
  await sleep(1500);
  await h.waitFor(READY, 30000);
  log("meta CSP present:", await c.evaluate(`Boolean(document.querySelector('meta[http-equiv="Content-Security-Policy"]'))`), "| theme-init script:", await c.evaluate(`[...document.scripts].map((s) => s.getAttribute('src')).join(',')`));
  await c.evaluate(`window.__csp = []; document.addEventListener('securitypolicyviolation', (e) => window.__csp.push(e.violatedDirective + ' ' + e.blockedURI));`);
  await answerPicker(c, PARENT);
  await h.setViewport(1280, 720, 1);
  await h.clickByName("New project");
  await sleep(400);
  await h.clickByName("Choose folder and create");
  await h.waitFor(`document.body.textContent.includes('is open.')`, 20000);
  await h.clickByName("Verify", ".stagebar");
  await h.clickByName("Compile and run the testbench");
  await h.waitFor(`document.body.textContent.includes('sim passed')`, 60000);
  const results = {};
  for (const t of ["dark", "light"]) {
    if ((await c.evaluate("document.documentElement.dataset.theme")) !== t) await h.clickByName("Toggle theme");
    await sleep(500);
    msgs.push(`-- theme ${await c.evaluate("document.documentElement.dataset.theme")}`);
    // Surfer: close an open waveform tab, then open it again so the iframe and its wasm load in this theme.
    await h.clickByName("Close waves.vcd");
    await sleep(300);
    await h.clickByName("Open waveform");
    await sleep(5000);
    const surfer = await c.evaluate(`(() => { const f = document.querySelector('iframe'); const d = f?.contentDocument; return { iframe: f?.src ?? null, canvas: Boolean(d?.querySelector('canvas')), size: d ? d.documentElement.innerHTML.length : 0 }; })()`);
    // ELK: start the bundled elk-worker (worker-src 'self') and lay out a two-node graph.
    const elk = await c.evaluate(`new Promise((res) => {
      const w = new Worker('/assets/${ELK_WORKER}');
      const t = setTimeout(() => res('timeout'), 8000);
      w.onerror = (e) => { clearTimeout(t); res('error ' + e.message); };
      w.onmessage = (e) => { clearTimeout(t); res('ok ' + JSON.stringify(e.data).slice(0, 80)); };
      w.postMessage({ id: 1, cmd: 'layout', graph: { id: 'root', children: [{ id: 'a', width: 10, height: 10 }, { id: 'b', width: 10, height: 10 }], edges: [{ id: 'e', sources: ['a'], targets: ['b'] }] }, options: {} });
    })`);
    results[t] = { surfer, elk, violations: await c.evaluate("window.__csp") };
    await h.shot(`csp-${t}`);
  }
  log(JSON.stringify(results, null, 1));
  log(JSON.stringify(msgs, null, 1));
  c.ws.close();
  stop();
}

// Top self-time functions during a reload (V8 sampling profiler): finds the largest avoidable start-up cost.
async function profile() {
  launch({ fresh: false });
  const c = await connect();
  const h = helpers(c);
  await h.waitFor(READY, 30000);
  await c.send("Profiler.enable");
  await c.send("Profiler.setSamplingInterval", { interval: 200 });
  await c.send("Profiler.start");
  await c.send("Page.reload");
  await sleep(300);
  await h.waitFor(READY, 30000);
  const { profile: p } = await c.send("Profiler.stop");
  const self = new Map();
  const byId = new Map(p.nodes.map((n) => [n.id, n]));
  p.samples.forEach((id, i) => {
    const n = byId.get(id);
    const key = `${n.callFrame.functionName || "(anon)"} ${n.callFrame.url.split("/").pop()}:${n.callFrame.lineNumber}`;
    self.set(key, (self.get(key) ?? 0) + (p.timeDeltas[i] ?? 0));
  });
  for (const [k, v] of [...self.entries()].sort((a, b) => b[1] - a[1]).slice(0, 25)) log((v / 1000).toFixed(1).padStart(8), "ms", k);
  c.ws.close();
  stop();
}

// Debug helper: opens a project, applies a viewport and evaluates --expr (and optional --stage, --shot name).
async function evalMode() {
  launch({ fresh: true });
  const c = await connect();
  const h = helpers(c);
  await h.waitFor(READY, 30000);
  await answerPicker(c, PARENT);
  await h.setViewport(Number(args.w ?? 1280), Number(args.h ?? 720), Number(args.dsf ?? 1));
  await h.clickByName("New project");
  await sleep(400);
  await h.clickByName("Choose folder and create");
  await h.waitFor(`document.body.textContent.includes('is open.')`, 20000);
  if (args.stage) await h.clickByName(args.stage, ".stagebar");
  await sleep(600);
  if (args.shot) await h.shot(args.shot);
  if (args.expr) log(JSON.stringify(await c.evaluate(args.expr), null, 1));
  c.ws.close();
  stop();
}

// First-use pass: what a new user sees, step by step. Each step prints the visible controls and a text excerpt.
const LOOK = String.raw`(() => ({
  controls: [...document.querySelectorAll('button, [role=tab]')].filter((e) => e.getClientRects().length && !e.disabled).map((e) => (e.getAttribute('aria-label') || e.title || e.textContent.trim()).slice(0, 40)).filter(Boolean),
  disabled: [...document.querySelectorAll('button:disabled')].filter((e) => e.getClientRects().length).map((e) => (e.getAttribute('aria-label') || e.title || e.textContent.trim()).slice(0, 40)),
  text: (document.querySelector('.shell__main')?.innerText ?? '').split(/[ \n\t]+/).join(' ').slice(0, 500),
}))()`;

async function flow() {
  launch({ fresh: true });
  const c = await connect();
  const h = helpers(c);
  await c.send("Page.enable");
  await h.waitFor(READY, 30000);
  await h.setViewport(1280, 720, 1);
  await answerPicker(c, PARENT);
  const look = async (label) => {
    const v = await c.evaluate(LOOK);
    log("--", label);
    log("  controls:", JSON.stringify(v.controls));
    log("  disabled:", JSON.stringify(v.disabled));
    log("  text:", v.text);
  };
  const click = async (name, within) => {
    const ok = await h.clickByName(name, within);
    log(ok ? "click" : "MISSING", name);
    await sleep(500);
    return ok;
  };
  await h.shot("01-launch");
  await look("launch");
  await click("New project");
  await h.shot("02-new-project-dialog");
  await click("Choose folder and create");
  await h.waitFor(`document.body.textContent.includes('is open.')`, 20000);
  await sleep(800);
  await h.shot("03-project-created");
  await look("project created");
  await click("rtl", ".sidebar");
  const files = await c.evaluate(`[...document.querySelectorAll('.pt-row')].map((e) => e.title)`);
  log("tree", JSON.stringify(files));
  await c.evaluate(`[...document.querySelectorAll('.pt-row')].find((e) => /\.v$/.test(e.title))?.click()`);
  await h.waitFor(`document.querySelector('.monaco-editor') !== null`, 15000);
  await sleep(1500);
  await h.shot("04-editor-open");
  await look("editor open");
  await click("Verify", ".stagebar");
  await h.shot("05-verify-stage");
  await look("verify stage");
  await click("Compile and run the testbench");
  await sleep(1500);
  await h.shot("06-sim-running");
  await h.waitFor(`!document.querySelector('[aria-label="Cancel run"], .ui-btn[title="Cancel run"]')`, 60000);
  await sleep(2500);
  await h.shot("07-sim-finished");
  await look("after simulation");
  await click("Open waveform");
  await sleep(4000);
  await h.shot("08-waveform");
  await look("waveform");
  const frames = await c.evaluate(`[...document.querySelectorAll('iframe')].map((f) => f.src + ' ' + f.getBoundingClientRect().width + 'x' + f.getBoundingClientRect().height)`);
  log("iframes", JSON.stringify(frames));
  c.ws.close();
  stop();
}

// Q4: the assistant's model status in the real app. READ-ONLY: it calls model_status, model_catalog and model_recommend
// (GET requests and POST /api/show to the local Ollama), opens the model manager from the status bar and takes a
// screenshot. It never presses Download, Prepare context or Use, so nothing is pulled, created or changed.
async function assistant() {
  launch({ fresh: true });
  const c = await connect();
  const h = helpers(c);
  if (!(await h.waitFor(READY, 60000))) throw new Error("the app did not become ready");
  const call = (cmd, a) => c.evaluate(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(a)}).then((v) => JSON.stringify(v))`);
  const status = JSON.parse(await call("model_status", { root: null }));
  log("model_status", JSON.stringify({ provider: status.provider, model: status.model, state: status.local.state, installed: status.local.ollama_installed, running: status.local.running, models: status.local.models, store: status.local.store, context: status.local.context, next: status.local.next_step }, null, 1));
  const catalog = JSON.parse(await call("model_catalog", {}));
  log("model_catalog", catalog.models.map((m) => `${m.tag} ${m.licence_label}`).join(" | "));
  const rec = JSON.parse(await call("model_recommend", {}));
  log("model_recommend", rec.recommendation.tag, "-", rec.recommendation.reason);
  const opened = await h.clickByName("Assistant:");
  log("status bar item found", opened);
  await h.waitFor(`document.querySelector('[role=dialog]') !== null && document.body.textContent.includes('Local model (Ollama)')`, 15000);
  await sleep(1500);
  await h.shot("q4-real-model-manager");
  const text = await c.evaluate(`document.querySelector('[role=dialog]')?.textContent ?? ''`);
  log("dialog text:", text.slice(0, 700));
  await h.clickByName("Close");
  c.ws.close();
  stop();
}

// W10: the website gallery. The real app, a real project, one screenshot per screen in dark and light at 1440x900.
// Needs a built app (`--exe`, with tauri/custom-protocol) and YoWASP Yosys in a venv (`--tools <venv>\Scripts`). The first Yosys run compiles it (minutes).
// Run folders of the engine (LibreLane) come from `--spm-run` (a real run of examples/golden/spm), copied into a project
// copy, so those two screens (Implement, Analyze) show a stored "sample run", not something produced now.
//   node scripts/site-shots.mjs [--work <dir>] [--tools <dir with yowasp-yosys>] [--spm-run <run dir>] [--out <dir>] [--only a,b]
async function site() {
  const WIDTH = 1440, HEIGHT = 900;
  const tools = args.tools ?? "F:\\IndieSilicon-downloads\\w10-venv\\Scripts";
  const spm = join(WORK, "spm");
  // Note: the app's settings and recent projects go to %APPDATA%\dev.indiesilicon.studio whatever the environment says (BACKLOG, W10).
  Object.assign(EXTRA_ENV, { INDIE_TOOL_PATH: tools, YOWASP_CACHE_DIR: join(WORK, "yowasp") });
  if (args["spm-run"]) {
    // A project copy of examples/golden/spm with a stored real run. `runs/flow/latest` is the pointer the app writes after a run.
    const name = String(args["spm-name"] ?? "20261130-111347");
    rmSync(spm, { recursive: true, force: true });
    cpSync(resolve(dirname(fileURLToPath(import.meta.url)), "../../examples/golden/spm"), spm, { recursive: true });
    cpSync(resolve(String(args["spm-run"])), join(spm, "runs", "flow", name), { recursive: true });
    writeFileSync(join(spm, "runs", "flow", "latest"), name);
  }
  const want = (n) => !args.only || String(args.only).split(",").includes(n);
  launch({ fresh: true });
  // The demo project is made by the CLI and opened from Home's Recent designs, which lists only the two demo projects
  // (no folder picker: the page cannot answer the native one any more). Back up and restore the real recent.json yourself.
  const indie = String(args.indie ?? "F:/IndieSilicon-downloads/target-install/debug/indie.exe");
  const counter = join(PARENT, "my_counter");
  execFileSync(indie, ["new", counter, "--template", "counter", "--quiet"], { stdio: "ignore" });
  const appData = join(process.env.APPDATA, "dev.indiesilicon.studio");
  mkdirSync(appData, { recursive: true });
  const at = (minAgo) => new Date(Date.now() - minAgo * 60000).toISOString();
  writeFileSync(join(appData, "recent.json"), JSON.stringify({ projects: [{ path: counter, opened_at: at(0) }, ...(args["spm-run"] ? [{ path: spm, opened_at: at(90) }] : [])] }));
  const c = await connect();
  const h = helpers(c);
  c.listeners.push((m) => {
    if (m.method === "Runtime.consoleAPICalled" && m.params.type === "error") log("console.error:", m.params.args.map((a) => a.value ?? a.description).join(" ").slice(0, 200));
  });
  await c.send("Runtime.enable");
  if (!(await h.waitFor(READY, 60000)) && !(await h.waitFor(`document.body.textContent.length > 0`, 1000))) throw new Error("the app did not start");
  await h.setViewport(WIDTH, HEIGHT, 1);
  await answerPicker(c, PARENT);
  const theme = () => c.evaluate("document.documentElement.dataset.theme");
  // Both themes of the current screen: dark first, then light (the next screen starts light, so it is toggled back).
  const both = async (name) => {
    if (!want(name)) return;
    for (const t of ["dark", "light"]) {
      if ((await theme()) !== t) await h.clickByName("Toggle theme");
      await sleep(700);
      await h.shot(`${name}-${t}`);
    }
  };
  const stage = async (s) => {
    await h.clickByName(s, ".stagebar");
    await sleep(600);
  };
  const dock = async (t) => {
    await c.evaluate(`[...document.querySelectorAll('.bottom__tablist [role=tab]')].find((e) => e.textContent.trim().startsWith(${JSON.stringify(t)}))?.click()`);
    await sleep(500);
  };
  const done = (what, ok) => log(ok ? "ok  " : "FAIL", what);
  await h.shot("00-start");
  // First-run wizard (9E): the app's own state call marks it finished, so Home shows.
  await c.evaluate(`window.__TAURI_INTERNALS__.invoke('onboarding_state_save', { state: { version: 1, completed: true, steps: {}, wsl_reboot_pending: false } }).catch((e) => String(e))`).then((r) => r && log("onboarding_state_save:", r));
  await c.send("Page.reload");
  done("ready", await h.waitFor(READY, 30000));
  await answerPicker(c, PARENT);
  const bar = `(document.querySelector('.statusbar')?.textContent ?? '')`;
  const idle = `!/running/.test(${bar})`;

  // 1. The counter project from Recent designs.
  const openRecent = async (name) => {
    await h.clickByName("Home", "[role=tablist]");
    await sleep(800);
    return c.evaluate(`(() => { const r = [...document.querySelectorAll('[role=row]')].find((e) => e.textContent.includes(${JSON.stringify(name)})); r?.click(); return !!r; })()`);
  };
  done("my_counter row", await openRecent("my_counter"));
  done("project open", await h.waitFor(`${bar}.includes('my_counter')`, 20000));
  await sleep(1500);

  // 2. Verify: real iverilog run (lint, then the testbench), the Tests list, the Logs and the Surfer waveform.
  await stage("Verify");
  await h.clickByName("Lint");
  await sleep(1500);
  done("lint done", await h.waitFor(idle, 60000));
  // The Tests view's Waveform box saves a waveform with the run.
  await h.clickByName("Waveform");
  await sleep(400);
  await h.clickByName("Run", ".actionstrip");
  await sleep(1000);
  done("sim passed", await h.waitFor(`${bar}.includes('sim: PASS')`, 60000));
  await sleep(1500);
  await dock("Logs");
  await h.clickByName("Open waveform");
  await sleep(7000);
  await both("verify");

  // 3. Synthesize: real Yosys (YoWASP from --tools; the first run compiles it and can take minutes), then the schematic.
  await stage("Synthesize");
  await h.clickByName("Run generic Yosys synthesis");
  await sleep(2000);
  done("synth finished", await h.waitFor(`${idle} && /synth: \\d+ cells/.test(document.body.textContent)`, 900000));
  await sleep(1500);
  await h.clickByName("Build schematic");
  await sleep(2000);
  done("schematic drawn", await h.waitFor(`!document.body.textContent.includes('Building the schematic')`, 120000));
  await sleep(2500);
  await dock("Runs"); // the Yosys log line shows the tool's install path, which can hold the user's name
  await both("synthesize");

  // 4. Design with the stage pills filled in and the Runs dock; then Home, with the project's last run cards.
  await stage("Design");
  const openTree = (name) => c.evaluate(`[...document.querySelectorAll('.pt-row')].find((e) => e.textContent.trim() === ${JSON.stringify(name)})?.click()`);
  await openTree("rtl");
  await sleep(500);
  await openTree("counter.v");
  await sleep(2500);
  await dock("Runs");
  await both("design");
  // The command palette over the Design stage (the stage bar's own button; Monaco swallows Ctrl+K as a chord).
  await h.clickByName("Command palette (Ctrl+K)");
  await sleep(600);
  await both("palette");
  await c.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
  await sleep(400);
  await h.clickByName("Home", "[role=tablist]");
  await h.clickByName("Hide panel");
  await sleep(1000);
  await both("home");
  await h.clickByName("Show panel");

  // 5. Assistant model manager (read-only: model_status, model_catalog; no Download, Prepare or Use).
  if (await h.clickByName("Assistant:")) {
    await h.waitFor(`document.querySelector('[role=dialog]') !== null`, 15000);
    await sleep(2500);
    await both("assistant");
    await h.clickByName("Close");
    await sleep(400);
  }

  // 6. The spm project with a stored real LibreLane run, Analyze (signoff). Implement is not shot: the flow graph does not load the
  // step states of a stored run (all steps read "pending") and the engine is not installed here, so there is no honest Implement screen.
  await stage("Design");
  done("spm row", await openRecent("spm"));
  done("spm open", await h.waitFor(`${bar}.includes('spm')`, 20000));
  await sleep(2000);
  await stage("Analyze");
  await sleep(1500);
  await h.clickByName("Read reports");
  await sleep(4000);
  await both("analyze");

  if (args.hold) await sleep(Number(args.hold) * 1000); // leave the app up for DevTools probing
  c.ws.close();
  stop();
}

const modes = { cold, scale, csp, profile, eval: evalMode, flow, assistant, site };
if (!modes[mode]) {
  console.error("usage: u6b-real-app.mjs cold|scale|csp|profile|eval|flow|assistant|site");
  process.exit(2);
}
await modes[mode]();
process.exit(0);
