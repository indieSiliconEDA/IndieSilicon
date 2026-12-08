// The assistant's public API: stores for the model manager and the autopilot run, and the actions the screens
// call. Thin on purpose: every action is one bridge call (hard rule 3); the logic is in core. Nothing starts
// without a click: no download, no preparation, no run.

import { showActivity } from "../../core/layout.ts";
import { createStore, safeStorage, useStore } from "../../core/store.ts";
import { openTab } from "../../core/tabs.ts";
import { getProjectRoot } from "../project/api.ts";
import { assistantBridge } from "./bridge.ts";
import { idleRun, reduceRun, startingRun } from "./run.ts";
import { here } from "./view.ts";
import type { RunState } from "./run.ts";
import type { AutopilotArgs, AutopilotPayload, Catalog, GuideSource, ModelChoice, ModelStatus, PrepareResult, PullEvent, PullPayload, PullResult, RecommendView } from "./types.ts";

export const AUTOPILOT_ACTIVITY = "autopilot";

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

// ---- model status, catalog, choice ----

export interface PullState {
  tag: string;
  running: boolean;
  event: PullEvent | null;
  result: PullResult | null;
  error: string | null;
}

export interface ModelState {
  status: ModelStatus | null;
  statusError: string | null;
  checking: boolean;
  catalog: Catalog | null;
  recommend: RecommendView | null;
  /** The model manager dialog is open. */
  managerOpen: boolean;
  /** The catalog tag whose licence the person is reading (the download has not started). */
  licenceFor: string | null;
  pull: PullState | null;
  prepare: { busy: boolean; result: PrepareResult | null; error: string | null };
  choiceError: string | null;
  /** Starting Ollama on app start: "starting", or why it was not started (null: nothing to say). */
  autostart: { starting: boolean; note: string | null };
}

const initialModel = (): ModelState => ({
  status: null,
  statusError: null,
  checking: false,
  autostart: { starting: false, note: null },
  catalog: null,
  recommend: null,
  managerOpen: false,
  licenceFor: null,
  pull: null,
  prepare: { busy: false, result: null, error: null },
  choiceError: null,
});

export const modelStore = createStore<ModelState>(initialModel());

export function useModel<S>(select: (s: ModelState) => S): S {
  return useStore(modelStore, select);
}

/** Asks core what is on this machine (read-only). */
/** Picks a folder and makes it Ollama's model folder. Resolves with a message for the person. */
export async function changeModelStore(): Promise<string | null> {
  const path = await assistantBridge.pickFolder("Choose the folder Ollama keeps models in");
  if (!path) return null;
  await assistantBridge.setStore(path);
  await refreshModel();
  return "Saved. Quit Ollama (tray icon, Quit) and start it again so it uses the new folder. Models already downloaded stay in the old folder.";
}

let lastCheck = 0;
/** The active chat tab's own model (null: the default). The status describes the model that chat uses. */
let statusChoice: ModelChoice | null = null;

export function setStatusChoice(choice: ModelChoice | null): void {
  if (JSON.stringify(choice) === JSON.stringify(statusChoice)) return;
  statusChoice = choice;
  void refreshModel();
}

/** `quiet`: a background re-check, which does not show "checking" or disable the buttons. */
export async function refreshModel(quiet = false): Promise<void> {
  // Checks can finish out of order (one asks Ollama, one does not); only the newest one counts,
  // or an answer for "no project" could overwrite the open project's model.
  const check = ++lastCheck;
  if (!quiet) modelStore.set((s) => ({ ...s, checking: true }));
  try {
    const status = await assistantBridge.status(getProjectRoot(), statusChoice);
    if (check === lastCheck) modelStore.set((s) => ({ ...s, status, statusError: null, checking: false }));
  } catch (e) {
    if (check === lastCheck) modelStore.set((s) => ({ ...s, statusError: message(e), checking: false }));
  }
}

/**
 * Ollama started (or a model pulled) after the last check is noticed without "Check again":
 * re-checks when the window gets focus, and every few seconds while the local model is not ready.
 * Returns the stop function.
 */
export function watchModel(everyMs = 8000): () => void {
  const quietCheck = () => {
    const s = modelStore.get();
    if (!s.checking && !document.hidden) void refreshModel(true);
  };
  const timer = setInterval(() => {
    const st = modelStore.get().status;
    if (st?.provider === "local" && st.local.state !== "ready") quietCheck();
  }, everyMs);
  window.addEventListener("focus", quietCheck);
  return () => {
    clearInterval(timer);
    window.removeEventListener("focus", quietCheck);
  };
}

/**
 * App start: when the assistant uses a local model and Ollama is not running, starts it (only if the
 * model is downloaded; core decides and says why not), then checks again.
 */
export async function autostartModel(): Promise<void> {
  const st = modelStore.get().status;
  if (st?.provider !== "local" || here(st).state !== "ollama_not_running") return;
  modelStore.set((s) => ({ ...s, autostart: { starting: true, note: null } }));
  let note: string | null;
  try {
    note = await assistantBridge.autostart(getProjectRoot());
  } catch (e) {
    note = message(e);
  }
  modelStore.set((s) => ({ ...s, autostart: { starting: false, note } }));
  await refreshModel(true);
}

/** Loads the catalog and the size suggestion once (both are read-only). */
async function loadCatalog(): Promise<void> {
  if (modelStore.get().catalog) return;
  try {
    const [catalog, recommend] = await Promise.all([assistantBridge.catalog(), assistantBridge.recommend()]);
    modelStore.set((s) => ({ ...s, catalog, recommend }));
  } catch (e) {
    modelStore.set((s) => ({ ...s, statusError: message(e) }));
  }
}

export function openModelManager(): void {
  modelStore.set((s) => ({ ...s, managerOpen: true, choiceError: null }));
  void refreshModel();
  void loadCatalog();
}

export function closeModelManager(): void {
  modelStore.set((s) => ({ ...s, managerOpen: false, licenceFor: null }));
}

/** Opens the licence step of one model. Only a later click on Download starts anything. */
export function readLicence(tag: string | null): void {
  modelStore.set((s) => ({ ...s, licenceFor: tag }));
}

/** Opens one allow-listed page (the Ollama download page, a licence) in the browser. */
export async function openLink(url: string): Promise<void> {
  try {
    await assistantBridge.openLink(url);
  } catch (e) {
    modelStore.set((s) => ({ ...s, choiceError: message(e) }));
  }
}

const chosen = new Set<() => void | Promise<void>>();

/** Called after the person saved a model choice (the current chat follows it, the AI panel re-reads which model answers). */
export function onModelChosen(cb: () => void | Promise<void>): () => void {
  chosen.add(cb);
  return () => chosen.delete(cb);
}

/** Saves "answer with this" in the project's indie.toml, then re-reads the status. */
/** Stores the key of a cloud endpoint (OS keychain, that host only). The error, if any, shows in the form. */
export async function saveEndpointKey(url: string, key: string): Promise<boolean> {
  try {
    await assistantBridge.setEndpointKey(url, key);
    return true;
  } catch (e) {
    modelStore.set((s) => ({ ...s, choiceError: `The API key was not saved: ${message(e)}` }));
    return false;
  }
}

/** Endpoint models the person saved, newest first (the key stays in the keychain, never here). */
export interface RecentEndpoint {
  endpoint: string;
  model: string;
  allow_remote: boolean;
}
const RECENT_KEY = "indie.recentEndpoints";
function readRecent(): RecentEndpoint[] {
  try {
    const v: unknown = JSON.parse(safeStorage.get(RECENT_KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((x): x is RecentEndpoint => typeof x?.endpoint === "string" && typeof x?.model === "string").map((x) => ({ ...x, allow_remote: x.allow_remote === true })) : [];
  } catch {
    return [];
  }
}
export const recentEndpointsStore = createStore<RecentEndpoint[]>(readRecent());
export function rememberEndpoint(e: RecentEndpoint): void {
  const next = [e, ...recentEndpointsStore.get().filter((x) => x.endpoint !== e.endpoint || x.model !== e.model)].slice(0, 8);
  recentEndpointsStore.set(next);
  safeStorage.set(RECENT_KEY, JSON.stringify(next));
}

/** Drops a saved endpoint model from the list (the API key for its address stays). */
export function forgetEndpoint(endpoint: string, model: string): void {
  const next = recentEndpointsStore.get().filter((x) => x.endpoint !== endpoint || x.model !== model);
  recentEndpointsStore.set(next);
  safeStorage.set(RECENT_KEY, JSON.stringify(next));
}

export async function chooseModel(choice: ModelChoice): Promise<boolean> {
  try {
    // No project, or a project without its own provider: the choice is saved app-wide.
    await assistantBridge.use(getProjectRoot(), choice);
    modelStore.set((s) => ({ ...s, choiceError: null }));
    // First the chat drops its own model (or the status would still describe that one), then re-read.
    await Promise.all([...chosen].map((cb) => cb()));
    await refreshModel();
    return true;
  } catch (e) {
    modelStore.set((s) => ({ ...s, choiceError: message(e) }));
    return false;
  }
}

// ---- download ----

/** Licences the person accepted in this session (so Resume after a cancel does not ask again). */
const accepted = new Map<string, string>();
export const acceptedLicence = (tag: string): string | undefined => accepted.get(tag);

/** Starts the download. `licenceId` is the id the person ticked in the licence step. */
export async function startPull(tag: string, licenceId: string): Promise<void> {
  accepted.set(tag, licenceId);
  modelStore.set((s) => ({ ...s, licenceFor: null, pull: { tag, running: true, event: null, result: null, error: null } }));
  try {
    await assistantBridge.pull(getProjectRoot(), tag, licenceId);
  } catch (e) {
    modelStore.set((s) => ({ ...s, pull: { tag, running: false, event: null, result: null, error: message(e) } }));
  }
}

export async function cancelPull(): Promise<void> {
  try {
    await assistantBridge.pullCancel();
  } catch (e) {
    modelStore.set((s) => (s.pull ? { ...s, pull: { ...s.pull, error: message(e) } } : s));
  }
}

export function handlePull(p: PullPayload): void {
  modelStore.set((s) => {
    if (p.type === "progress") {
      return { ...s, pull: { tag: p.tag, running: true, event: p.event, result: null, error: null } };
    }
    return { ...s, pull: { tag: p.tag, running: false, event: s.pull?.event ?? null, result: p.result, error: null } };
  });
  // A finished download is used right away.
  if (p.type === "result" && p.result.result === "done") void chooseModel({ provider: "local", model: p.tag });
}

/** "Prepare context": makes `<tag>-indie` with a larger context window. Only from the button. */
export async function prepareContext(tag: string): Promise<void> {
  modelStore.set((s) => ({ ...s, prepare: { busy: true, result: null, error: null } }));
  try {
    const result = await assistantBridge.prepare(getProjectRoot(), tag);
    modelStore.set((s) => ({ ...s, prepare: { busy: false, result, error: null } }));
    await refreshModel();
  } catch (e) {
    modelStore.set((s) => ({ ...s, prepare: { busy: false, result: null, error: message(e) } }));
  }
}

// ---- guide: citations ----

export const sourcesStore = createStore<GuideSource[]>([]);
/** The excerpt the person opened from a citation. */
export const citationStore = createStore<GuideSource | null>(null);

export function useSources(): GuideSource[] {
  return useStore(sourcesStore);
}

/** Adds the excerpts the guide gave the model for a turn (deduplicated by target). */
export function addSources(list: GuideSource[]): void {
  sourcesStore.set((all) => [...all.filter((a) => !list.some((n) => n.url_or_path === a.url_or_path)), ...list]);
}

export function clearSources(): void {
  sourcesStore.set([]);
}

export function openCitation(target: string): boolean {
  const hit = sourcesStore.get().find((s) => s.url_or_path === target);
  if (hit) citationStore.set(hit);
  return !!hit;
}

export function closeCitation(): void {
  citationStore.set(null);
}

// ---- autopilot ----

export const runStore = createStore<RunState>(idleRun());

export function useRun<S>(select: (s: RunState) => S): S {
  return useStore(runStore, select);
}

export function handleAutopilot(p: AutopilotPayload): void {
  runStore.set((s) => reduceRun(s, p));
}

export const runError = createStore<string | null>(null);

export const AUTOPILOT_TAB_KIND = "autopilot";

/** Opens the autopilot in the editor area, where the diffs and the timeline have room. */
export function openAutopilot(): void {
  openTab({ id: "autopilot", kind: AUTOPILOT_TAB_KIND, title: "Autopilot" });
}

/** The Monitor's place in the right side bar, under the AI assistant. */
export const MONITOR_ACTIVITY = "autopilot-monitor";

/** Opens the Monitor: the model's text and tool calls of the current run, live. */
export function openMonitor(): void {
  showActivity("right", MONITOR_ACTIVITY);
}

/** `/autopilot <prompt>` in the chat (ADR-020): the same run as the tab's Run button, files waiting for
 * approval, shown in the Autopilot tab. Returns why it did not start, or null. */
export async function runAutopilotFromChat(prompt: string): Promise<string | null> {
  const { phase } = runStore.get();
  if (phase !== "idle" && phase !== "finished") return "an autopilot run is already going. Stop it or wait for it, then try again.";
  openAutopilot();
  await startRun({ prompt, approve_all: false });
  return runError.get();
}

/** Starts a run (the "Run" button). One run at a time; Rust refuses a second one. */
export async function startRun(args: AutopilotArgs): Promise<void> {
  const root = getProjectRoot();
  if (!root) {
    runError.set("Open a project first.");
    return;
  }
  runError.set(null);
  runStore.set(startingRun());
  try {
    // The model the chat shows (and the readiness check above the Run button used).
    await assistantBridge.autopilotStart(root, statusChoice ? { ...args, choice: statusChoice } : args);
  } catch (e) {
    runStore.set(idleRun());
    runError.set(message(e));
  }
}

/** Approve, reject or leave (`pending`) the batch the run waits on. Nothing is written without `approve`. */
export async function decideBatch(batch: number, decision: "approve" | "reject" | "pending"): Promise<void> {
  try {
    await assistantBridge.autopilotDecide(batch, decision);
  } catch (e) {
    runError.set(message(e));
  }
}

export async function stopRun(): Promise<void> {
  try {
    await assistantBridge.autopilotCancel();
  } catch (e) {
    runError.set(message(e));
  }
}

/** Back to the prompt box after a finished run. */
export function newRun(): void {
  runStore.set(idleRun());
  runError.set(null);
}

export function showAutopilot(): void {
  showActivity("right", AUTOPILOT_ACTIVITY);
}

/** Test helper. */
export function resetAssistantState(): void {
  modelStore.set(initialModel());
  accepted.clear();
  runStore.set(idleRun());
  runError.set(null);
  sourcesStore.set([]);
  citationStore.set(null);
}
