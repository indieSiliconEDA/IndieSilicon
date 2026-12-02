// Light and dark screenshots of the key screens (docs/ui/u5c/). Headless Edge over the DevTools protocol against `vite`
// (no Tauri, no OS dialog, no keystrokes): the app's own modules are imported in the page and its stores are
// filled from the Rust fixtures (src/ipc/fixtures), so the panels run their real code.
//
//   npx vite --port 1452 --strictPort          (in app/, another terminal)
//   node scripts/ui-shots-u5c.mjs --url http://localhost:1452 --out ../docs/ui/u5c --profile <temp dir on F:>

import { spawn } from "node:child_process";
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const arg = (name, fallback) => {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : fallback;
};
const url = arg("url", "http://localhost:1452");
const out = arg("out", "../docs/ui/u5c");
const profile = arg("profile", "F:\\IndieSilicon-downloads\\tmp\\u5c-edge-profile");
const edge = arg("edge", "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe");
const port = Number(arg("port", "9334"));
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
  const [ipc, project, runs, dock, layout, problems, tabs, home, stages, theme] = await Promise.all([
    imp("/src/ipc/index.ts"), imp("/src/features/project/api.ts"), imp("/src/features/runs/api.ts"),
    imp("/src/features/runs/dock.ts"), imp("/src/core/layout.ts"), imp("/src/features/problems/api.ts"), imp("/src/core/tabs.ts"),
    imp("/src/features/home/api.ts"), imp("/src/features/stages/api.ts"), imp("/src/core/theme.ts"),
  ]);
  const fx = async (n) => (await imp("/src/ipc/fixtures/" + n + ".json")).default;
  const rows = ipc.parseDockRuns(await fx("runs_list"));
  ipc.setDockApi({ runsList: async () => rows, runLog: async () => ({ text: ["$ [native] yosys -q synth.ys", "Executing SYNTH pass."].join(String.fromCharCode(10)), truncated: false, total_bytes: 60 }) });
  const info = ipc.parseProjectInfo(await fx("project_info"));
  project.projectStore.set({ info, tree: ipc.parseTree(await fx("tree")), loading: false, error: null });
  stages.statusStore.set(ipc.parseProjectStatus(await fx("project_status_mixed")));
  home.recentStore.set(ipc.parseRecentProjects(await fx("recent_projects")));
  home.summaryStore.set(ipc.parseProjectSummary(await fx("project_summary_mixed")));
  const rec = (op, diagnostics) => ({ op, ok: false, summary: "", run_dir: "C:/proj/runs/" + op + "/20261126-100200", started: "2026-11-26T10:02:00+00:00", duration_ms: 420, commands: [], diagnostics, metrics: {}, artifacts: [] });
  const d = (severity, message, file, line, code) => ({ severity, tool: "verilator", message, file: file ? "C:/proj/" + file : undefined, line, code });
  runs.runsStore.set((s) => ({ ...s, latest: { lint: rec("lint", [d("error", "Signal 'busy' has no driver", "rtl/counter.v", 37), d("warning", "Operator ASSIGNW expects 8 bits", "rtl/counter.v", 14, "WIDTH"), d("note", "Lint finished with 1 error")]) } }));
  await dock.refreshRuns();
  window.__u5c = { dock, layout, tabs, home, theme, imp };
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
  await send("Page.navigate", { url });
  await sleep(3000);
  console.log(await run(SETUP));
  const U = "window.__u5c";
  const stage = (id) => run(`${U}.layout.setStage("${id}")`);

  for (const mode of ["dark", "light"]) {
    await run(`${U}.theme.setThemePref("${mode}")`);
    await run(`${U}.layout.showBottomPanel("runs")`);
    await run(`${U}.home.openHome()`);
    await stage("design");
    await shot(`${mode}-01-home.png`);
    for (const [i, id] of ["design", "verify", "synthesize", "implement", "analyze"].entries()) {
      await stage(id);
      await shot(`${mode}-0${i + 2}-stage-${id}.png`);
    }
    await run(`${U}.layout.showBottomPanel("messages")`);
    await shot(`${mode}-07-dock-messages.png`);
    await run(`${U}.layout.showBottomPanel("terminal")`);
    await shot(`${mode}-08-dock-terminal.png`);
    await run(`${U}.layout.showBottomPanel("runs")`);
    await shot(`${mode}-09-dock-runs.png`);
    const cmd = await run(`(async () => { const r = await ${U}.imp("/src/core/registry.ts"); await r.runCommand("settings.open"); return "ok"; })()`);
    await shot(`${mode}-10-settings.png`);
  }
  await send("Browser.close").catch(() => undefined);
} finally {
  try {
    ws?.close();
  } catch {
    /* ignore */
  }
  proc.kill();
  await sleep(500);
  rmSync(profile, { recursive: true, force: true });
}
