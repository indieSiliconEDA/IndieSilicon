// UI quality checks in headless Edge over the DevTools protocol (no Tauri, no OS dialog; keys go to the page
// through CDP, never to the OS). Needs Edge and a running `vite`; not part of scripts/check.sh.
//
//   npx vite --port 1461 --strictPort                      (in app/, another terminal)
//   node scripts/ui-quality.mjs axe                        axe-core (WCAG 2.2 AA) + focus-ring walk, dark and light
//   node scripts/ui-quality.mjs shots --update             rewrite the baseline  ../docs/ui/visual/
//   node scripts/ui-quality.mjs shots                      compare with the baseline; exit 1 on a change
//   node scripts/ui-quality.mjs q4                         the assistant screens of Track Q (task Q4) into ../docs/ui/q4/
//
// Options: --url --port (DevTools) --profile --edge --base (baseline dir) --out (actual/diff dir, outside the repo)
// Compare rule (docs/ui/README.md): a pixel counts as changed when any channel differs by more than TOLERANCE
// (anti-aliasing noise); a screen fails when more than MAX_CHANGED of its pixels changed.

import { spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { inflateSync } from "node:zlib";

const here = dirname(fileURLToPath(import.meta.url));
const arg = (name, fallback) => {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : fallback;
};
const mode = process.argv[2];
const update = process.argv.includes("--update");
const review = process.argv.includes("--review"); // also print the nodes axe could not decide ("incomplete")
const url = arg("url", "http://localhost:1461");
const base = arg("base", join(here, "../../docs/ui/visual"));
const q4dir = arg("q4dir", join(here, "../../docs/ui/q4"));
const out = arg("out", "F:\\IndieSilicon-downloads\\tmp\\u6a-actual");
const profile = arg("profile", "F:\\IndieSilicon-downloads\\tmp\\u6a-edge-profile");
const edge = arg("edge", "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe");
const port = Number(arg("port", "9361"));
const W = 1360;
const H = 860;
const TOLERANCE = 8; // per channel, 0..255
const MAX_CHANGED = 0.001; // 0.1 % of the pixels
if (!["axe", "shots", "q4"].includes(mode)) {
  console.error("usage: ui-quality.mjs axe | shots [--update] | q4");
  process.exit(2);
}

// ---- PNG: just enough to read Edge's screenshots (8-bit RGB or RGBA, not interlaced) ----
function decodePng(buf) {
  let pos = 8;
  let w = 0, h = 0, ct = 0;
  const idat = [];
  while (pos < buf.length) {
    const len = buf.readUInt32BE(pos);
    const type = buf.toString("ascii", pos + 4, pos + 8);
    const body = buf.subarray(pos + 8, pos + 8 + len);
    if (type === "IHDR") [w, h, ct] = [body.readUInt32BE(0), body.readUInt32BE(4), body[9]];
    if (type === "IDAT") idat.push(body);
    pos += 12 + len;
  }
  const bpp = ct === 6 ? 4 : 3;
  const raw = inflateSync(Buffer.concat(idat));
  const px = Buffer.alloc(w * h * bpp);
  const stride = w * bpp;
  for (let y = 0; y < h; y++) {
    const f = raw[y * (stride + 1)];
    for (let i = 0; i < stride; i++) {
      const x = raw[y * (stride + 1) + 1 + i];
      const a = i >= bpp ? px[y * stride + i - bpp] : 0;
      const b = y > 0 ? px[(y - 1) * stride + i] : 0;
      const c = y > 0 && i >= bpp ? px[(y - 1) * stride + i - bpp] : 0;
      const p = a + b - c;
      const pr = Math.min(Math.abs(p - a), Math.abs(p - b), Math.abs(p - c));
      const paeth = pr === Math.abs(p - a) ? a : pr === Math.abs(p - b) ? b : c;
      px[y * stride + i] = (x + [0, a, b, (a + b) >> 1, paeth][f]) & 255;
    }
  }
  return { w, h, bpp, px };
}
function changedFraction(a, b) {
  const A = decodePng(a);
  const B = decodePng(b);
  if (A.w !== B.w || A.h !== B.h) return 1;
  let n = 0;
  for (let i = 0; i < A.w * A.h; i++) {
    for (let c = 0; c < 3; c++) {
      if (Math.abs(A.px[i * A.bpp + c] - B.px[i * B.bpp + c]) > TOLERANCE) {
        n++;
        break;
      }
    }
  }
  return n / (A.w * A.h);
}

// ---- Edge over DevTools (the harness of ui-shots-u5c.mjs) ----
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
const settle = async () => {
  await run("document.fonts.ready.then(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))");
  await sleep(300);
};
const key = async (k, code, vk, modifiers = 0) => {
  const p = { key: k, code, windowsVirtualKeyCode: vk, modifiers };
  await send("Input.dispatchKeyEvent", { type: "rawKeyDown", ...p });
  await send("Input.dispatchKeyEvent", { type: "keyUp", ...p });
};

// ---- page-side setup: the app's own stores filled from the Rust fixtures ----
const SETUP = `(async () => {
  const imp = (p) => import(/* @vite-ignore */ p);
  const [ipc, project, runs, dock, layout, problems, tabs, home, stages, theme, signoff, sparse, dialogs, registry] = await Promise.all([
    imp("/src/ipc/index.ts"), imp("/src/features/project/api.ts"), imp("/src/features/runs/api.ts"),
    imp("/src/features/runs/dock.ts"), imp("/src/core/layout.ts"), imp("/src/features/problems/api.ts"), imp("/src/core/tabs.ts"),
    imp("/src/features/home/api.ts"), imp("/src/features/stages/api.ts"), imp("/src/core/theme.ts"),
    imp("/src/features/signoff/api.ts"), imp("/src/features/signoff/parse.ts"), imp("/src/core/dialogs.ts"), imp("/src/core/registry.ts"),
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
  const report = async (n) => sparse.parseReport((await imp("/src/features/signoff/fixtures/" + n + ".json")).default);
  const onb = await imp("/src/features/onboarding/api.ts");
  const onbModel = await imp("/src/features/onboarding/model.ts");
  const onbFx = (await imp("/src/features/onboarding/fixtures/onboarding.json")).default;
  // The first-run wizard in a given state (no Tauri: the store is filled, nothing is loaded).
  const wizard = (steps, over) => {
    const base = onbModel.parseDetect(onbFx.detect);
    onb.wizardStore.set((s) => ({ ...s, loaded: true, detect: { ...base, ...over }, state: { version: 1, completed: false, steps, wsl_reboot_pending: false }, pdks: onbModel.parsePdks(onbFx.pdks), error: null }));
  };
  // The assistant screens (Q4): the stores filled from the Rust fixtures, a fake bridge (no Tauri), the run replayed from events.
  const asst = await imp("/src/features/assistant/api.ts");
  const asstParse = await imp("/src/features/assistant/parse.ts");
  const asstBridge = await imp("/src/features/assistant/bridge.ts");
  const asstRun = await imp("/src/features/assistant/run.ts");
  const agent = await imp("/src/features/agent/api.ts");
  const agentParse = await imp("/src/features/agent/parse.ts");
  const af = async (n) => (await imp("/src/features/assistant/fixtures/" + n + ".json")).default;
  const T0 = Date.parse("2026-11-30T12:00:00Z"); // the fixed clock of the shots; the run started 60 s before it
  const asstCatalog = asstParse.parseCatalog(await af("catalog"));
  const asstRecommend = asstParse.parseRecommend(await af("recommend"));
  let current = asstParse.parseModelStatus(await af("status_ready"));
  asstBridge.setAssistantBridge({
    status: async () => current, catalog: async () => asstCatalog, recommend: async () => asstRecommend,
    pull: async () => undefined, pullCancel: async () => true, prepare: async () => asstParse.parsePrepare(await af("prepare_result")),
    use: async () => undefined, openLink: async () => undefined, guideSearch: async () => [], autopilotStart: async () => 1,
    autopilotDecide: async () => true, autopilotCancel: async () => true, onPull: async () => () => undefined, onAutopilot: async () => () => undefined,
  });
  const q4 = {
    asst, agent,
    model: async (n) => { current = asstParse.parseModelStatus(await af("status_" + n)); asst.modelStore.set((s) => ({ ...s, status: current, catalog: asstCatalog, recommend: asstRecommend, statusError: null })); },
    // Replays the first N events of a fixture, timestamps shifted to the fixed clock.
    run: async (name, upto) => {
      asst.runStore.set(asstRun.idleRun());
      for (const p of (await af(name)).slice(0, upto)) asst.handleAutopilot(asstParse.parseAutopilotPayload({ ...p, ts_ms: T0 - 60000 + (p.ts_ms - 1000) }));
    },
    pull: async (name) => asst.handlePull(asstParse.parsePullPayload(await af(name))),
    sources: async () => { asst.addSources(asstParse.parseGuideSources(await af("guide_sources"))); },
    chat: async () => {
      agent.resetAgentState();
      const srcs = await af("guide_sources");
      for (const e of [{ type: "guide_sources", sources: srcs }, { type: "text_delta", text: "Run the testbench with indie sim [source: reference/cli.md#indie-sim]. It writes a waveform you can open in Verify." }, { type: "turn_complete" }])
        agent.handleAgentPayload(agentParse.parseAgentPayload({ turn: 1, ts_ms: T0, event: e }));
      asst.addSources(asstParse.parseGuideSources(srcs));
      q4.keepAgent();
    },
    pdk: async (kind) => stages.statusStore.set(ipc.parseProjectStatus(await fx("project_status_" + kind))),
    reset: () => { agent.resetAgentState(); q4.keepAgent(); asst.resetAssistantState(); asst.modelStore.set((s) => ({ ...s, status: current, catalog: asstCatalog, recommend: asstRecommend })); },
  };
  const agentBridge = await imp("/src/features/agent/bridge.ts");
  const agentStatus = { configured: true, source: null, model: "qwen2.5-coder:7b" };
  agentBridge.setAgentBridge({ status: async () => agentStatus, send: async () => 1, cancel: async () => true, reset: async () => 1, preview: async () => ({}), applyEdit: async () => ({}), rejectEdit: async () => undefined, setModel: async () => undefined, close: async () => undefined, onEvent: async () => () => undefined });
  q4.keepAgent = () => agent.agentStore.set((s) => ({ ...s, status: agentStatus }));
  q4.keepAgent();
  await q4.model("ready");
  window.__q = { dock, layout, tabs, home, theme, dialogs, registry, signoff, report, wizard, q4 };
  return "ok";
})()`;

const U = "window.__q";
const stage = (id) => run(`${U}.layout.setStage("${id}")`);
const cmd = (id) => run(`${U}.registry.runCommand("${id}")`);
const closeAll = () => run(`${U}.dialogs.closeDialog()`);
// The report goes in before the Analyze stage opens: the signoff browser reads the reports itself when it finds none (and fails without Tauri).
const showReport = (name) => run(`(async () => { const r = await ${U}.report("${name}"); ${U}.signoff.signoffStore.set((s) => ({ ...s, report: r, loading: false, error: null })); })()`);
const SCREENS = [
  ["01-home", async () => { await run(`${U}.home.openHome()`); await stage("design"); }],
  ...["design", "verify", "synthesize", "implement", "analyze"].map((id, i) => [`0${i + 2}-stage-${id}`, async () => stage(id)]),
  ["07-dock-runs", async () => { await stage("verify"); await run(`${U}.layout.showBottomPanel("runs")`); }],
  ["08-dock-messages", async () => run(`${U}.layout.showBottomPanel("messages")`)],
  ["09-dock-terminal", async () => run(`${U}.layout.showBottomPanel("terminal")`)],
  ["10-settings", async () => { await run(`${U}.layout.showBottomPanel("runs")`); await cmd("settings.open"); }],
  ["11-signoff", async () => { await showReport("report_learning"); await stage("analyze"); await cmd("signoff.open"); }],
  ["12-palette", async () => { await stage("design"); await run(`${U}.dialogs.openDialog("palette")`); }],
  ["14-assistant-model-manager", async () => { await q4Reset(); await run(`${U}.q4.model("model_missing")`); await run(`${U}.q4.asst.openModelManager()`); }],
  ["15-assistant-autopilot-approval", async () => { await q4Reset(); await cmd("assistant.autopilot"); await run(`${U}.q4.run("autopilot_fab", 4)`); }],
];
// The assistant screens (Q4). Each starts from a clean slate: no dialog, no autopilot tab, no right panel, a fresh run.
const q4Reset = async () => {
  await closeAll();
  await run(`${U}.q4.asst.closeModelManager(); ${U}.q4.asst.closeCitation(); ${U}.tabs.closeTab("autopilot"); ${U}.layout.layoutStore.set((s) => ({ ...s, rightActivity: null, bottomOpen: true })); ${U}.q4.reset()`);
  await run(`${U}.q4.pdk("mixed")`);
  await stage("design");
};
const q4Manager = (state, extra) => async () => {
  await q4Reset();
  await run(`${U}.q4.model("${state}")`);
  await run(`${U}.q4.asst.openModelManager()`);
  if (extra) await run(extra);
};
const q4Auto = (name, upto, learning) => async () => {
  await q4Reset();
  if (learning) await run(`${U}.q4.pdk("learning")`);
  await run(`${U}.layout.layoutStore.set((s) => ({ ...s, bottomOpen: false }))`);
  await cmd("assistant.autopilot");
  if (name) await run(`${U}.q4.run("${name}", ${upto})`);
};
const Q4 = [
  ["q4-01-ai-panel-model-line", async () => { await q4Reset(); await run(`${U}.q4.chat()`); await run(`${U}.layout.showActivity("right", "agent")`); }],
  ["q4-02-manager-ready", q4Manager("ready")],
  ["q4-03-manager-ollama-missing", q4Manager("ollama_missing")],
  ["q4-04-manager-ollama-not-running", q4Manager("ollama_not_running")],
  ["q4-05-manager-model-missing", q4Manager("model_missing")],
  ["q4-06-manager-needs-context", q4Manager("model_needs_context")],
  ["q4-07-manager-endpoint-not-allowed", q4Manager("endpoint_not_allowed")],
  ["q4-08-licence-3b", q4Manager("model_missing", `${U}.q4.asst.readLicence("qwen2.5-coder:3b")`)],
  ["q4-09-download-progress", q4Manager("model_missing", `${U}.q4.pull("pull_progress")`)],
  ["q4-10-download-cancelled", q4Manager("model_missing", `${U}.q4.pull("pull_cancelled")`)],
  ["q4-11-citation", async () => { await q4Reset(); await run(`${U}.q4.chat()`); await run(`${U}.q4.asst.openCitation("reference/cli.md#indie-sim")`); }],
  ["q4-12-autopilot-form", q4Auto(null, 0)],
  ["q4-13-autopilot-running", q4Auto("autopilot_fab", 12)],
  ["q4-14-autopilot-approval", q4Auto("autopilot_fab", 4)],
  ["q4-15-autopilot-report-fab", q4Auto("autopilot_fab", 99)],
  ["q4-16-autopilot-report-learning", q4Auto("autopilot_learning", 99, true)],
  ["q4-17-autopilot-stopped", q4Auto("autopilot_stopped", 99, true)],
];
// Extra axe-only screens (not in the visual baseline).
const AXE_ONLY = [
  ["signoff-fail", async () => { await showReport("report_fail"); await stage("analyze"); await cmd("signoff.open"); }],
  ["palette-no-match", async () => { await run(`${U}.dialogs.openDialog("palette")`); await run(`(() => { const i = document.querySelector(".palette__input"); const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set; set.call(i, "zzzzqq"); i.dispatchEvent(new Event("input", { bubbles: true })); })()`); }],
  ["dialog-about", async () => run(`${U}.dialogs.openDialog("about")`)],
  // File > User Manual, each of its three pages.
  ["manual-app", async () => cmd("help.manual")],
  ["manual-commands", async () => { await cmd("help.manual"); await run(`[...document.querySelectorAll('.manual [role="tab"]')][1].click()`); }],
  ["manual-cli", async () => { await cmd("help.manual"); await run(`[...document.querySelectorAll('.manual [role="tab"]')][2].click()`); }],
  // First-run wizard: the check step, the WSL2 step (restart explained), the engine step with an error, the PDK step.
  ["wizard-check", async () => { await run(`${U}.wizard({}, { engine: { current: null, previous: null } })`); await cmd("onboarding.open"); }],
  ["wizard-wsl", async () => { await run(`${U}.wizard({ check: { status: "done", message: null }, tools: { status: "done", message: null } }, { wsl: "not_installed", engine: { current: null, previous: null } })`); await cmd("onboarding.open"); }],
  ["wizard-engine", async () => { await run(`${U}.wizard({ check: { status: "done", message: null }, tools: { status: "done", message: null }, wsl: { status: "done", message: null } }, { wsl: "ready", engine: { current: null, previous: null } })`); await cmd("onboarding.open"); }],
  ["wizard-pdk", async () => { await run(`${U}.wizard({ check: { status: "done", message: null }, tools: { status: "done", message: null }, wsl: { status: "done", message: null }, engine: { status: "skipped", message: null } }, { wsl: "ready", engine: { current: null, previous: null } })`); await cmd("onboarding.open"); }],
];

// ---- axe and the focus walk (page side) ----
const AXE_TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];
// Third-party DOM we do not own: Monaco, xterm, the Surfer iframe. Listed as exclusions in docs/status/U6a-a11y-regression.md.
const AXE_EXCLUDE = [[".monaco-editor"], [".xterm"], ["iframe"]];
const ALLOW = JSON.parse(readFileSync(join(here, "axe-allow.json"), "utf8")); // every entry is documented in docs/status/U6a-a11y-regression.md
const axeScreen = () =>
  run(`(async () => {
    const r = await axe.run({ include: [document], exclude: ${JSON.stringify(AXE_EXCLUDE)} }, { runOnly: { type: "tag", values: ${JSON.stringify(AXE_TAGS)} }, resultTypes: ["violations", "incomplete"] });
    const cut = (n) => ({ target: n.target.join(" "), summary: (n.failureSummary || "").split(String.fromCharCode(10)).slice(1, 3).join(" ").slice(0, 160) });
    const allowed = (v, n) => ${JSON.stringify(ALLOW)}.some((a) => a.rule === v.id && n.target.join(" ") === a.selector);
    r.violations = r.violations.map((v) => ({ ...v, nodes: v.nodes.filter((n) => !allowed(v, n)) })).filter((v) => v.nodes.length);
    return { violations: r.violations.map((v) => ({ id: v.id, impact: v.impact, nodes: v.nodes.length, first: v.nodes.slice(0, 3).map(cut) })), incomplete: r.incomplete.map((v) => ({ id: v.id, n: v.nodes.length, first: v.nodes.slice(0, 4).map((n) => n.target.join(" ") + "  " + ((n.any[0] || n.none[0] || {}).message || "").slice(0, 90)) })) };
  })()`);

// Tab through the page and report each stop: a visible focus indicator, a name, a target of at least 24 px.
const WALK = `(() => {
  const el = document.activeElement;
  if (!el || el === document.body) return null;
  const cs = getComputedStyle(el);
  const lab = el.labels && el.labels[0];
  const r = (lab || el).getBoundingClientRect();
  const shows = (c) => (c.outlineStyle !== "none" && parseFloat(c.outlineWidth) > 0) || c.boxShadow !== "none";
  const ring = shows(cs) || (el.parentElement && shows(getComputedStyle(el.parentElement))); // a wrapper may carry the ring (:focus-within)
  const name = el.getAttribute("aria-label") || (lab && lab.textContent.trim().slice(0, 30)) || el.textContent.trim().slice(0, 30) || el.title || el.getAttribute("placeholder") || "";
  return { tag: el.tagName.toLowerCase() + (el.getAttribute("role") ? "[" + el.getAttribute("role") + "]" : "") + (el.className && typeof el.className === "string" ? "." + el.className.split(" ")[0] : ""), name, ring, w: Math.round(r.width), h: Math.round(r.height), sig: el.tagName + el.className + name };
})()`;
async function walk(label, max = 60) {
  await run("document.body.focus(); document.activeElement && document.activeElement.blur && document.activeElement.blur()");
  const seen = new Set();
  const problems = [];
  let stops = 0;
  for (let i = 0; i < max; i++) {
    await key("Tab", "Tab", 9);
    const s = await run(WALK);
    if (!s || seen.has(s.sig)) break;
    seen.add(s.sig);
    stops++;
    if (!s.ring) problems.push(`no visible focus indicator: ${s.tag} "${s.name}"`);
    if (!s.name) problems.push(`no name: ${s.tag}`);
    // Splitters are 4 px lines judged by axe (spacing exception); widening them would cover the scrollbars next to them.
    if ((s.w < 24 || s.h < 24) && !s.tag.includes("[separator]")) problems.push(`target ${s.w}x${s.h} < 24: ${s.tag} "${s.name}"`);
  }
  return { label, stops, problems };
}

let proc;
try {
  mkdirSync(out, { recursive: true });
  proc = spawn(edge, [`--remote-debugging-port=${port}`, `--user-data-dir=${profile}`, "--headless=new", `--window-size=${W},${H}`, "--hide-scrollbars", "--no-first-run", "about:blank"], { stdio: "ignore" });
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
  await send("Emulation.setDeviceMetricsOverride", { width: W, height: H, deviceScaleFactor: 1, mobile: false });
  // Deterministic shots: fixed clock, no motion, no blinking caret.
  await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "reduce" }] });
  await send("Page.addScriptToEvaluateOnNewDocument", {
    source: `{ const T = Date.parse("2026-11-30T12:00:00Z"), D = Date; globalThis.Date = class extends D { constructor(...a) { super(...(a.length ? a : [T])); } static now() { return T; } };
      addEventListener("DOMContentLoaded", () => { const s = document.createElement("style"); s.textContent = "*{caret-color:transparent!important}"; document.head.append(s); }); }`,
  });
  await send("Page.navigate", { url });
  await sleep(3000);
  console.log(await run(SETUP));
  if (mode === "axe") await run(readFileSync(join(here, "../node_modules/axe-core/axe.min.js"), "utf8"));

  let failures = 0;
  for (const theme of ["dark", "light"]) {
    await run(`${U}.theme.setThemePref("${theme}")`);
    // The empty terminal is left out of the baseline (size); axe still visits it.
    const only = arg("only", null); // q4 --only <prefix>: capture any listed screen, e.g. manual-
    const screens =
      mode === "axe" ? [...SCREENS, ...AXE_ONLY, ...Q4] : mode === "q4" ? (only ? [...SCREENS, ...AXE_ONLY, ...Q4].filter(([n]) => n.startsWith(only)) : Q4) : SCREENS.filter(([n]) => !n.includes("terminal"));
    for (const [name, open] of screens) {
      await closeAll();
      await open();
      await settle();
      const label = `${theme}-${name}`;
      if (mode === "axe") {
        const r = await axeScreen();
        if (r.violations.length) failures += r.violations.length;
        console.log(`${r.violations.length ? "FAIL" : "ok  "} ${label}${r.incomplete.length ? "  (needs review: " + r.incomplete.map((i) => i.id + " x" + i.n).join(", ") + ")" : ""}`);
        if (review) for (const i of r.incomplete) for (const t of i.first) console.log(`   review ${i.id}: ${t}`);
        for (const v of r.violations) {
          console.log(`   ${v.id} [${v.impact}] x${v.nodes}`);
          for (const n of v.first) console.log(`      ${n.target}  ${n.summary}`);
        }
      } else if (mode === "q4") {
        const { data } = await send("Page.captureScreenshot", { format: "png" });
        mkdirSync(q4dir, { recursive: true });
        writeFileSync(join(q4dir, `${label}.png`), Buffer.from(data, "base64"));
        console.log("wrote", label);
      } else {
        const { data } = await send("Page.captureScreenshot", { format: "png" });
        const png = Buffer.from(data, "base64");
        const file = `${label}.png`;
        if (update) {
          mkdirSync(base, { recursive: true });
          writeFileSync(join(base, file), png);
          console.log("wrote", file, Math.round(png.length / 1024) + " KB");
        } else if (!existsSync(join(base, file))) {
          failures++;
          console.log(`FAIL ${file}: no baseline (run with --update)`);
        } else {
          const f = changedFraction(png, readFileSync(join(base, file)));
          writeFileSync(join(out, file), png);
          if (f > MAX_CHANGED) failures++;
          console.log(`${f > MAX_CHANGED ? "FAIL" : "ok  "} ${file}  ${(f * 100).toFixed(3)} % changed`);
        }
      }
    }
    if (mode === "axe") {
      await q4Reset();
      await closeAll();
      await stage("design");
      await run(`${U}.home.openHome()`);
      for (const s of ["design", "verify"]) {
        await stage(s);
        await settle();
        const w = await walk(`${theme}-walk-${s}`);
        console.log(`${w.problems.length ? "FAIL" : "ok  "} ${w.label}: ${w.stops} tab stops`);
        for (const p of w.problems) console.log("   " + p);
        failures += w.problems.length;
      }
    }
  }
  if (mode === "shots" && !update && failures) console.log(`actual images of this run: ${out}`);
  await send("Browser.close").catch(() => undefined);
  process.exitCode = failures ? 1 : 0;
} finally {
  try {
    ws?.close();
  } catch {
    /* ignore */
  }
  proc?.kill();
  await sleep(500);
  rmSync(profile, { recursive: true, force: true });
}
