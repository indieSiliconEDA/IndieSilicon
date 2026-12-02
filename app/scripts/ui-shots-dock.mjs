// Screenshots of the bottom dock (docs/ui/u4/). Headless Edge over the DevTools protocol against `vite`
// (no Tauri, no OS dialog, no keystrokes): the app's own modules are imported in the page and its stores are
// filled from the Rust fixtures (src/ipc/fixtures), so the panels run their real code.
//
//   npx vite --port 1451 --strictPort          (in app/, another terminal)
//   node scripts/ui-shots-dock.mjs --url http://localhost:1451 --out ../docs/ui/u4 --profile <temp dir on F:>

import { spawn } from "node:child_process";
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const arg = (name, fallback) => {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : fallback;
};
const url = arg("url", "http://localhost:1451");
const out = arg("out", "../docs/ui/u4");
const profile = arg("profile", "F:\\IndieSilicon-downloads\\tmp\\u4-edge-profile");
const edge = arg("edge", "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe");
const port = Number(arg("port", "9333"));
mkdirSync(out, { recursive: true });

const proc = spawn(edge, [`--remote-debugging-port=${port}`, `--user-data-dir=${profile}`, "--headless=new", "--window-size=1360,900", "--hide-scrollbars", "--no-first-run", "about:blank"], { stdio: "ignore" });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let ws;
let nextId = 1;
const pending = new Map();
const send = (method, params = {}) =>
  new Promise((resolve, reject) => {
    const id = nextId++;
    pending.set(id, { resolve, reject });
    ws.send(JSON.stringify({ id, method, params }));
  });

async function connect() {
  for (let i = 0; i < 50; i++) {
    try {
      const targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
      const page = targets.find((t) => t.type === "page");
      if (page) return page.webSocketDebuggerUrl;
    } catch {
      /* not up yet */
    }
    await sleep(200);
  }
  throw new Error("Edge did not start");
}

const run = async (expression) => {
  const r = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
  return r.result.value;
};
const shot = async (name) => {
  await sleep(350);
  const { data } = await send("Page.captureScreenshot", { format: "png" });
  writeFileSync(join(out, name), Buffer.from(data, "base64"));
  console.log("wrote", name);
};

// ---- the page-side setup (runs inside the app) ----
const SETUP = `(async () => {
  const imp = (p) => import(/* @vite-ignore */ p);
  const [ipc, project, runs, dock, layout, problems, tabs] = await Promise.all([
    imp("/src/ipc/index.ts"), imp("/src/features/project/api.ts"), imp("/src/features/runs/api.ts"),
    imp("/src/features/runs/dock.ts"), imp("/src/core/layout.ts"), imp("/src/features/problems/api.ts"), imp("/src/core/tabs.ts"),
  ]);
  const rows = ipc.parseDockRuns((await imp("/src/ipc/fixtures/runs_list.json")).default);
  const log = [];
  for (let i = 1; i <= 220; i++) {
    log.push(i % 37 === 0 ? "%%ERROR: rtl/uart_tx.v:" + i + ": signal 'busy' has no driver" : i % 11 === 0 ? "%%Warning-WIDTH: rtl/uart_tx.v:" + (i + 3) + ": Operator ASSIGNW expects 8 bits" : i === 1 ? "$ [native] verilator --lint-only -Wall rtl/uart_tx.v" : "  checking module uart_tx, step " + i);
  }
  ipc.setDockApi({ runsList: async () => rows, runLog: async () => ({ text: log.join("\\n") + "\\n", truncated: false, total_bytes: 9000 }) });
  project.projectStore.set({ info: { name: "uart_tx", root: "C:/work/uart_tx", top: "uart_tx", backends: [] }, tree: [], loading: false, error: null });
  const rec = (op, diagnostics) => ({ op, ok: false, summary: "", run_dir: "C:/work/uart_tx/runs/" + op + "/20261126-100200", started: "2026-11-26T10:02:00+00:00", duration_ms: 420, commands: [], diagnostics, metrics: {}, artifacts: [] });
  const d = (severity, message, file, line, code) => ({ severity, tool: "verilator", message, file: file ? "C:/work/uart_tx/" + file : undefined, line, code });
  runs.runsStore.set((s) => ({ ...s,
    latest: {
      lint: rec("lint", [d("error", "Signal 'busy' has no driver", "rtl/uart_tx.v", 37), d("error", "Unknown module 'baud_gen'", "rtl/uart_top.v", 12), d("warning", "Operator ASSIGNW expects 8 bits", "rtl/uart_tx.v", 14, "WIDTH"), d("warning", "Signal 'parity' is not used", "rtl/uart_tx.v", 22, "UNUSED"), d("note", "Lint finished with 2 errors")]),
      synth: rec("synth", [d("warning", "Wire 'tx_shift' is used but has no driver", "rtl/uart_top.v", 40), d("note", "Executed ABC pass")]),
    } }));
  await dock.refreshRuns();
  layout.setSize("bottomHeight", 330);
  window.__u4 = { dock, runs, layout, ipc, project, tabs };
  return "ok";
})()`;

try {
  ws = new WebSocket(await connect());
  ws.onmessage = (m) => {
    const msg = JSON.parse(m.data);
    const p = msg.id ? pending.get(msg.id) : null;
    if (p) {
      pending.delete(msg.id);
      if (msg.error) p.reject(new Error(msg.error.message));
      else p.resolve(msg.result);
    }
  };
  await new Promise((r) => (ws.onopen = r));
  await send("Page.enable");
  await send("Emulation.setDeviceMetricsOverride", { width: 1360, height: 900, deviceScaleFactor: 1, mobile: false });
  await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "dark" }] });
  await send("Page.navigate", { url });
  await sleep(3000);
  console.log(await run(SETUP));
  const U = "window.__u4";
  const setInput = (label, value) =>
    run(`(() => { const el = document.querySelector('input[aria-label="${label}"]'); const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set; set.call(el, ${JSON.stringify(value)}); el.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  const click = (selector, text) =>
    run(`(() => { const els = [...document.querySelectorAll(${JSON.stringify(selector)})]; const el = els.find((e) => !${JSON.stringify(text ?? "")} || e.textContent.includes(${JSON.stringify(text ?? "")})); el.click(); })()`);

  // 1 Runs
  await run(`${U}.layout.showBottomPanel("runs")`);
  await click('[role="row"]', "Lint");
  await shot("01-runs.png");
  // 2 Runs with a live row
  await run(`${U}.runs.runsStore.set((s) => ({ ...s, current: { runId: "run-live", op: "sim", cancelling: false } }))`);
  await sleep(1300);
  await shot("02-runs-live.png");
  await run(`${U}.runs.runsStore.set((s) => ({ ...s, current: null }))`);
  // 3 Logs with a search
  await click('[role="row"]', "Lint");
  await run(`${U}.layout.showBottomPanel("logs")`);
  await sleep(500);
  await setInput("Find in log", "error");
  await click('button[aria-label="Next match"]');
  await shot("03-logs-search.png");
  // 4 Messages, all severities
  await run(`${U}.layout.showBottomPanel("messages")`);
  await shot("04-messages.png");
  // 5 Messages filtered to errors
  await click(".msg__chip", "Warnings");
  await click(".msg__chip", "Info");
  await shot("05-messages-errors-only.png");
  // 6 Terminal
  await run(`${U}.layout.showBottomPanel("terminal")`);
  await shot("06-terminal.png");
  await send("Browser.close").catch(() => undefined);
} finally {
  try {
    ws?.close();
  } catch {
    /* already closed */
  }
  proc.kill();
  await sleep(500);
  rmSync(profile, { recursive: true, force: true });
}
