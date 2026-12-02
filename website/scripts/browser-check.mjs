// Browser checks in headless Edge over the DevTools protocol (no OS dialog, keys go to the page through CDP only).
// Needs Microsoft Edge and a running `vite preview` (or any static server of dist/):
//   npm run build && npx vite preview --port 4173 --strictPort      (another terminal; stop it by port afterwards)
//   node scripts/browser-check.mjs [--url http://localhost:4173] [--out DIR] [--profile DIR] [--edge PATH] [--port 9371]
// It reports: requests to other origins (must be none), console errors and CSP violations, first-load transfer size, paint
// timings (not throttled, a local sanity check and not a Lighthouse score), horizontal overflow, the skip link, the gallery
// keyboard behaviour, the reduced-motion terminal, and axe-core (WCAG 2.2 AA) in dark and light. It saves full-page
// screenshots at 390, 768, 1280 and 1920 px, dark and light, into --out (outside the repo). Exit 1 on any failure.
import { spawn } from "node:child_process";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const arg = (n, d) => {
  const i = process.argv.indexOf(`--${n}`);
  return i >= 0 ? process.argv[i + 1] : d;
};
const url = arg("url", "http://localhost:4173");
const out = arg("out", "F:\\IndieSilicon-downloads\\tmp\\w7-shots");
const profile = arg("profile", "F:\\IndieSilicon-downloads\\tmp\\w7-edge-profile");
const edge = arg("edge", "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe");
const port = Number(arg("port", "9371"));
const WIDTHS = [390, 768, 1280, 1920];
const origin = new URL(url).origin;
mkdirSync(out, { recursive: true });

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let ws;
let nextId = 1;
const pending = new Map();
const listeners = [];
const send = (method, params = {}) =>
  new Promise((resolve, reject) => {
    const id = nextId++;
    pending.set(id, { resolve, reject });
    ws.send(JSON.stringify({ id, method, params }));
  });
const run = async (expression) => {
  const r = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
  return r.result.value;
};
async function connect() {
  for (let i = 0; i < 50; i++) {
    try {
      const page = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find((t) => t.type === "page");
      if (page) return page.webSocketDebuggerUrl;
    } catch {
      /* not up yet */
    }
    await sleep(200);
  }
  throw new Error("Edge did not start");
}

const failures = [];
const note = (ok, msg) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${msg}`);
  if (!ok) failures.push(msg);
};
const AXE_TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];

async function load({ theme, width, reduced }) {
  const consoleMsgs = [];
  const requests = [];
  let bytes = 0;
  const off = [];
  const on = (method, fn) => listeners.push([method, fn]);
  listeners.length = 0;
  on("Network.requestWillBeSent", (p) => requests.push(p.request.url));
  on("Network.loadingFinished", (p) => (bytes += p.encodedDataLength));
  on("Runtime.exceptionThrown", (p) => consoleMsgs.push(`exception: ${p.exceptionDetails.text} ${p.exceptionDetails.exception?.description ?? ""}`));
  on("Log.entryAdded", (p) => p.entry.level === "error" && consoleMsgs.push(`log: ${p.entry.text} ${p.entry.url ?? ""}`));
  await send("Network.clearBrowserCache");
  await send("Emulation.setDeviceMetricsOverride", { width, height: 900, deviceScaleFactor: 1, mobile: width < 600 });
  await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: reduced ? "reduce" : "no-preference" }, { name: "prefers-color-scheme", value: theme }] });
  await send("Page.navigate", { url: "about:blank" });
  // Seed the stored theme (the site's own key) before any page script runs.
  const { identifier } = await send("Page.addScriptToEvaluateOnNewDocument", { source: `try { localStorage.setItem("indiesilicon.site.theme", "${theme}"); localStorage.removeItem("indiesilicon.site.banner"); } catch (e) {}` });
  await send("Page.navigate", { url });
  await sleep(1500);
  await run("document.fonts.ready.then(() => 1)");
  const firstLoadBytes = bytes;
  return { consoleMsgs, requests, firstLoadBytes, identifier, off };
}

async function scrollAll() {
  const h = await run("document.documentElement.scrollHeight");
  for (let y = 0; y < h; y += 500) {
    await run(`window.scrollTo(0, ${y})`);
    await sleep(120);
  }
  await run("window.scrollTo(0, 0)");
  await sleep(800);
}

async function shot(name) {
  const { contentSize } = await send("Page.getLayoutMetrics");
  const r = await send("Page.captureScreenshot", { format: "png", captureBeyondViewport: true, clip: { x: 0, y: 0, width: contentSize.width, height: Math.ceil(contentSize.height), scale: 1 } });
  writeFileSync(join(out, `${name}.png`), Buffer.from(r.data, "base64"));
}

const proc = spawn(edge, [`--remote-debugging-port=${port}`, `--user-data-dir=${profile}`, "--headless=new", "--hide-scrollbars", "--no-first-run", "--disable-extensions", "about:blank"], { stdio: "ignore" });
try {
  ws = new WebSocket(await connect());
  await new Promise((r) => (ws.onopen = r));
  ws.onmessage = (m) => {
    const d = JSON.parse(m.data);
    if (d.id && pending.has(d.id)) {
      const { resolve, reject } = pending.get(d.id);
      pending.delete(d.id);
      if (d.error) reject(new Error(d.error.message));
      else resolve(d.result);
    } else if (d.method) listeners.filter(([n]) => n === d.method).forEach(([, f]) => f(d.params));
  };
  for (const d of ["Page", "Runtime", "Network", "Log"]) await send(`${d}.enable`);
  const axeSrc = readFileSync(join(here, "../node_modules/axe-core/axe.min.js"), "utf8");

  for (const theme of ["dark", "light"]) {
    for (const width of (process.env.W7_WIDTHS ? process.env.W7_WIDTHS.split(",").map(Number) : WIDTHS)) {
      const tag = `${theme}-${width}`;
      const s = await load({ theme, width, reduced: true });
      await scrollAll();
      const attr = await run("document.documentElement.dataset.theme");
      note(attr === theme, `${tag}: theme attribute is ${attr}`);
      const external = s.requests.filter((u) => !u.startsWith(origin) && !u.startsWith("data:"));
      note(external.length === 0, `${tag}: no requests to other origins${external.length ? " " + external.join(", ") : ""} (${s.requests.length} requests)`);
      note(s.consoleMsgs.length === 0, `${tag}: no console errors or CSP violations${s.consoleMsgs.length ? " " + s.consoleMsgs.join(" | ") : ""}`);
      const over = await run("document.documentElement.scrollWidth - window.innerWidth");
      note(over <= 0, `${tag}: no horizontal scroll (overflow ${over}px)`);
      if (width === 1280) note(s.firstLoadBytes < 3 * 1024 * 1024, `${tag}: first load ${(s.firstLoadBytes / 1024).toFixed(0)} KiB (< 3 MiB)`);
      await shot(tag);
      // axe, WCAG 2.2 AA
      await run(axeSrc);
      const r = await run(`axe.run(document, { runOnly: { type: "tag", values: ${JSON.stringify(AXE_TAGS)} }, resultTypes: ["violations", "incomplete"] }).then((r) => ({ v: r.violations.map((x) => ({ id: x.id, impact: x.impact, nodes: x.nodes.map((n) => n.target.join(" ")).slice(0, 4) })), i: r.incomplete.map((x) => ({ id: x.id, nodes: x.nodes.map((n) => n.target.join(" ") + " " + (n.any[0]?.message ?? "")).slice(0, 12) })) }))`);
      note(r.v.length === 0, `${tag}: axe violations ${JSON.stringify(r.v)}${r.i.length ? " (incomplete: " + JSON.stringify(r.i) + ")" : ""}`);
      await send("Page.removeScriptToEvaluateOnNewDocument", { identifier: s.identifier });
    }
  }

  // Normal motion at 1280 dark: paint timings, skip link, gallery keys, the terminal finishing by itself.
  const s = await load({ theme: "dark", width: 1280, reduced: false });
  const paints = await run(`JSON.stringify(performance.getEntriesByType("paint").map((p) => [p.name, Math.round(p.startTime)]))`);
  console.log(`info first paint timings (ms, local, not throttled): ${paints}`);
  await shot("dark-1280-motion-top");
  await run("document.querySelector('.skip').focus(); 1");
  note(await run("document.activeElement.classList.contains('skip') && document.activeElement.getBoundingClientRect().width > 20"), "skip link is focusable and becomes visible");
  await run("document.querySelector('#gallery').scrollIntoView(); document.querySelector('[role=tab]').focus(); 1");
  await send("Input.dispatchKeyEvent", { type: "rawKeyDown", key: "ArrowRight", code: "ArrowRight", windowsVirtualKeyCode: 39 });
  await send("Input.dispatchKeyEvent", { type: "keyUp", key: "ArrowRight", code: "ArrowRight", windowsVirtualKeyCode: 39 });
  await sleep(200);
  note(await run("document.querySelectorAll('[role=tab]')[1].getAttribute('aria-selected') === 'true' && document.activeElement === document.querySelectorAll('[role=tab]')[1]"), "gallery: ArrowRight moves focus and selection");
  await run("document.querySelector('#faq').scrollIntoView(); 1");
  await sleep(300);
  await run("document.querySelectorAll('#faq h3 button')[2].click(); 1");
  note(await run("!!document.querySelector('#faq [role=region]:not([hidden])') && document.querySelectorAll('#faq h3 button')[2].getAttribute('aria-expanded') === 'true'"), "FAQ: a question expands with aria-expanded");
  await run("document.querySelector('.term').scrollIntoView({block:'center'}); 1");
  await sleep(22000);
  const finished = await run("document.querySelector('.term pre[aria-hidden]').textContent.includes('NOT READY')");
  note(finished, "terminal replay reaches its last line by itself (22 s)");
  note(s.consoleMsgs.length === 0, `motion run: no console errors${s.consoleMsgs.length ? " " + s.consoleMsgs.join(" | ") : ""}`);
  await shot("dark-1280-motion-after-terminal");
  // reduced motion shows the final terminal state at once
  await load({ theme: "dark", width: 1280, reduced: true });
  note(await run("document.querySelector('.term pre[aria-hidden]').textContent.includes('NOT READY')"), "reduced motion: terminal shows its final state with no animation");
  note(await run("!document.querySelector('.term button')"), "reduced motion: no Replay button needed");
} finally {
  try {
    ws?.close();
  } catch {
    /* already closed */
  }
  spawn("taskkill", ["/PID", String(proc.pid), "/T", "/F"], { stdio: "ignore" }); // the whole Edge process tree
  await sleep(500);
  try {
    rmSync(profile, { recursive: true, force: true });
  } catch {
    /* Edge still holds a file; delete the folder by hand */
  }
}
console.log(failures.length ? `\n${failures.length} check(s) failed` : "\nall checks passed");
process.exit(failures.length ? 1 : 0);
