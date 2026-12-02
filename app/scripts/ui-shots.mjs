#!/usr/bin/env node
// Captures screenshots of every screen of the built desktop app that is reachable without running an
// EDA tool. It starts the app with WebView2's remote-debugging port, finds the page over
// http://127.0.0.1:<port>/json, and drives the UI through the DevTools protocol: clicks are dispatched
// on controls found by their accessible name (aria-label, title or text). No test hooks in the app.
//
//   node scripts/ui-shots.mjs [--exe <indie-app.exe>] [--out <dir>] [--project-parent <dir>]
//                             [--port 9222] [--only <substring>] [--verbose]
//
// Needs Node 24 (global WebSocket and fetch), no packages. The exe must embed the front end
// (`npm run build`, then `cargo build -p indie-app --features tauri/custom-protocol`).
// Windows only (WebView2). See docs/status/U0-design-language.md.

import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const args = Object.fromEntries(
  process.argv.slice(2).reduce((acc, a, i, all) => (a.startsWith("--") ? [...acc, [a.slice(2), all[i + 1]?.startsWith("--") || all[i + 1] === undefined ? true : all[i + 1]]] : acc), []),
);
const EXE = args.exe ?? "F:\\IndieSilicon-downloads\\target-ui\\debug\\indie-app.exe";
const OUT = resolve(args.out ?? join(here, "..", "..", "docs", "ui", "baseline"));
const PARENT = args["project-parent"] ?? "F:\\IndieSilicon-downloads\\ui-shots-project";
const PROFILE = "F:\\IndieSilicon-downloads\\ui-shots-profile";
const PORT = Number(args.port ?? 9222);
const WIDTH = 1360;
const HEIGHT = 860;
const PROJECT_NAME = "demo_counter";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const log = (...m) => console.log(...m);

for (const dir of [PARENT, PROFILE]) {
  if (!/ui-shots-/.test(dir)) throw new Error(`refusing to clear '${dir}'`);
  rmSync(dir, { recursive: true, force: true });
}
mkdirSync(PARENT, { recursive: true });
mkdirSync(OUT, { recursive: true });
for (const f of readdirSync(OUT)) if (f.endsWith(".png") && !args.only) rmSync(join(OUT, f));

const app = spawn(EXE, [], {
  env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}`, WEBVIEW2_USER_DATA_FOLDER: PROFILE },
  stdio: "ignore",
});
let stopped = false;
function stop() {
  if (stopped) return;
  stopped = true;
  try {
    execFileSync("taskkill", ["/PID", String(app.pid), "/T", "/F"], { stdio: "ignore" });
  } catch {
    // already gone
  }
}
process.on("exit", stop);
process.on("SIGINT", () => process.exit(130));

async function pageSocketUrl() {
  for (let i = 0; i < 120; i++) {
    try {
      const pages = await (await fetch(`http://127.0.0.1:${PORT}/json`)).json();
      const p = pages.find((x) => x.type === "page" && x.webSocketDebuggerUrl);
      if (p) return p.webSocketDebuggerUrl;
    } catch {
      // not listening yet
    }
    await sleep(500);
  }
  throw new Error("the app did not expose a DevTools page within 60 s");
}

const ws = new WebSocket(await pageSocketUrl());
await new Promise((res, rej) => {
  ws.onopen = res;
  ws.onerror = () => rej(new Error("DevTools socket failed"));
});
let nextId = 0;
const pending = new Map();
ws.onmessage = (ev) => {
  const m = JSON.parse(ev.data);
  const p = m.id && pending.get(m.id);
  if (!p) return;
  pending.delete(m.id);
  m.error ? p.rej(new Error(`${m.error.message}`)) : p.res(m.result);
};
const send = (method, params = {}) =>
  new Promise((res, rej) => {
    const id = ++nextId;
    pending.set(id, { res, rej });
    ws.send(JSON.stringify({ id, method, params }));
  });
async function evaluate(expression) {
  const r = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
  return r.result.value;
}

await send("Page.enable");
await send("Emulation.setDeviceMetricsOverride", { width: WIDTH, height: HEIGHT, deviceScaleFactor: 1, mobile: false });

// Finds a visible control by accessible name: aria-label, title, or its own text.
const FIND = `(name, within) => {
  const root = within ? document.querySelector(within) : document;
  if (!root) return null;
  const sel = 'button, [role=button], [role=tab], [role=menuitem], a, summary, label';
  const visible = (e) => e.getClientRects().length > 0;
  return [...root.querySelectorAll(sel)].find((e) => visible(e) && (e.getAttribute('aria-label') === name || e.title === name || e.textContent.trim() === name)) ?? null;
}`;
const clickByName = (name, within) =>
  evaluate(`(() => { const e = (${FIND})(${JSON.stringify(name)}, ${JSON.stringify(within ?? null)}); e?.click(); return Boolean(e); })()`);
const controls = () =>
  evaluate(`[...document.querySelectorAll('button, [role=tab]')].filter((e) => e.getClientRects().length).map((e) => e.getAttribute('aria-label') || e.title || e.textContent.trim()).filter(Boolean)`);
async function waitFor(expr, ms = 8000) {
  for (let t = 0; t < ms; t += 200) {
    if (await evaluate(expr).catch(() => false)) return true;
    await sleep(200);
  }
  return false;
}

const reached = [];
const missed = [];
let n = 0;
async function shot(name, note = "") {
  if (args.only && !name.includes(args.only)) return;
  await sleep(700);
  const { data } = await send("Page.captureScreenshot", { format: "png" });
  const file = `${String(++n).padStart(2, "0")}-${name}.png`;
  writeFileSync(join(OUT, file), Buffer.from(data, "base64"));
  reached.push(`${file}${note ? ` (${note})` : ""}`);
  log("shot", file);
}
async function step(label, name, within) {
  const ok = await clickByName(name, within);
  if (!ok) {
    missed.push(`${label}: control '${name}' not found`);
    log("MISSED", label, name);
  }
  await sleep(300);
  return ok;
}

await waitFor(`document.querySelector('.shell') !== null`, 30000);
await sleep(1500);
if (args.verbose) log("controls:", JSON.stringify(await controls()));

// The app follows the OS theme at start; the baseline is taken in dark, plus a few light shots at the end.
const setTheme = async (theme) => {
  if ((await evaluate("document.documentElement.dataset.theme")) !== theme) await clickByName("Toggle theme");
  await sleep(300);
};
await setTheme("dark");

// The native folder picker is an OS dialog the DevTools protocol cannot reach, so a PowerShell
// UI Automation helper fills it in. The app's own "new project" flow still runs end to end.
const pickFolder = (path) =>
  execFileSync("powershell", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", join(here, "ui-shots-pick-folder.ps1"), "-ProcessId", String(app.pid), "-Path", path], { stdio: "inherit", timeout: 30000 });

// 1. No project open.
await shot("no-project");
await step("new project", "New project");
await shot("no-project-new-form");

// 2. Create a project from the first template through the app's own flow.
await evaluate(`(() => {
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
  const input = document.querySelector('.form input');
  set.call(input, ${JSON.stringify(PROJECT_NAME)});
  input.dispatchEvent(new Event('input', { bubbles: true }));
})()`);
await sleep(200);
await step("create project", "Choose folder and create");
pickFolder(PARENT);
if (!(await waitFor(`document.querySelector('.sidebar-title__text') !== null`, 20000))) missed.push("create project: the project did not open");
await shot("project-explorer");

// 3. Left activity bar panels.
for (const [name, label] of [
  ["Outline", "outline"],
  ["Tests", "tests"],
  ["Coverage", "coverage"],
  ["Flow", "flow-history"],
]) {
  if (await step(label, name, ".activity-bar--left")) await shot(`panel-${label}`);
}
await step("explorer", "Explorer", ".activity-bar--left");

// 4. A file in the editor.
await evaluate(`(() => {
  [...document.querySelectorAll('.sidebar .tree-row')].find((e) => /rtl$/.test(e.title))?.click();
})()`);
await sleep(300);
const opened = await evaluate(`(() => {
  const f = [...document.querySelectorAll('.sidebar .tree-row')].find((e) => /\\.v$/.test(e.title));
  f?.click();
  return Boolean(f);
})()`);
if (opened) {
  await waitFor(`document.querySelector('.monaco-editor') !== null`, 15000);
  await sleep(1000);
  await shot("editor-file");
} else missed.push("editor: no .v file found in the explorer tree");

// 5. Tabs opened from the activity bar and toolbar, then bottom panels, then the right side bar.
for (const [name, label, within] of [
  ["Signoff", "signoff", ".activity-bar--left"],
  ["Layout", "layout", ".activity-bar--left"],
  ["Doctor", "doctor", ".activity-bar--left"],
  ["Settings", "settings", ".activity-bar--left"],
  ["Flow", "flow-toolbar", ".toolbar"],
  ["Flow config", "flow-config", ".toolbar"],
]) {
  if (!(await step(label, name, within))) continue;
  if (label === "doctor") await waitFor(`!document.body.textContent.includes('Probing tools')`, 40000); // version probes, WSL can be slow
  await shot(`tab-${label}`);
}
if (args.verbose) log("controls now:", JSON.stringify(await controls()));
for (const name of ["Output", "Problems", "Terminal", "Trace"]) {
  if (await step(`bottom ${name}`, name, ".bottom")) await shot(`bottom-${name.toLowerCase()}`);
}
if (await step("AI assistant", "AI assistant")) await shot("ai-assistant");

// 6. The same screens in light, for the colour-parity check in U5.
await setTheme("light");
await shot("light-tab-flow-config");
if (await step("settings", "Settings", ".activity-bar--left")) await shot("light-tab-settings");
if (await step("signoff", "Signoff", ".activity-bar--left")) await shot("light-tab-signoff");

log(JSON.stringify({ reached, missed }, null, 2));
ws.close();
stop();
process.exit(0);
