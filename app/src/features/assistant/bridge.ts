// The assistant screens' Tauri bridge. Same rules as the agent's: UI code never calls `invoke` directly, every
// response is validated, and tests swap the implementation with `setAssistantBridge`. The API key never appears.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

import { parseAutopilotPayload, parseCatalog, parseGuideSources, parseModelStatus, parsePrepare, parsePullPayload, parseRecommend } from "./parse.ts";
import type { AutopilotArgs, AutopilotPayload, Catalog, GuideSource, ModelChoice, ModelStatus, PrepareResult, PullPayload, RecommendView } from "./types.ts";

export const PULL_EVENT = "indie:model-pull";
export const AUTOPILOT_EVENT = "indie:autopilot-event";

export interface AssistantBridge {
  /** Saves the API key of a cloud endpoint in the OS keychain, for that host only ("" removes it). */
  setEndpointKey(url: string, key: string): Promise<void>;
  /** Read-only: asks the local server what it has. */
  status(root: string | null, choice: ModelChoice | null): Promise<ModelStatus>;
  /** Starts Ollama when the local model is downloaded and Ollama is not running. Null: fine; a string: why not. */
  autostart(root: string | null): Promise<string | null>;
  catalog(): Promise<Catalog>;
  recommend(): Promise<RecommendView>;
  /** Starts a download (only ever from a click). Progress and the result stream through `onPull`. */
  pull(root: string | null, tag: string, acceptLicence: string): Promise<void>;
  pullCancel(): Promise<boolean>;
  prepare(root: string | null, tag: string): Promise<PrepareResult>;
  /** `root` null: the app-wide choice (also used by projects that do not pick a provider). */
  use(root: string | null, choice: ModelChoice): Promise<void>;
  /** Sets the folder Ollama keeps models in (the user's OLLAMA_MODELS). Ollama must be restarted. */
  setStore(path: string): Promise<void>;
  /** The native folder picker. Null when cancelled. */
  pickFolder(title: string): Promise<string | null>;
  /** Opens one allow-listed page (the Ollama download page, a licence) in the browser. */
  openLink(url: string): Promise<void>;
  guideSearch(root: string | null, question: string): Promise<GuideSource[]>;
  autopilotStart(root: string, args: AutopilotArgs): Promise<number>;
  autopilotDecide(batch: number, decision: "approve" | "reject" | "pending"): Promise<boolean>;
  autopilotCancel(): Promise<boolean>;
  onPull(cb: (p: PullPayload) => void): Promise<() => void>;
  onAutopilot(cb: (p: AutopilotPayload) => void): Promise<() => void>;
}

async function call<T>(cmd: string, args: Record<string, unknown>, parse: (v: unknown) => T): Promise<T> {
  let raw: unknown;
  try {
    raw = await invoke(cmd, args);
  } catch (e) {
    // Tauri rejects with the string the Rust command returned.
    throw new Error(e instanceof Error ? e.message : String(e));
  }
  return parse(raw);
}

const nothing = () => undefined;
const yes = (v: unknown) => v === true;

export const tauriAssistantBridge: AssistantBridge = {
  setStore: (path) => call("model_set_store", { path }, () => undefined),
  pickFolder: async (title) => {
    const picked = await open({ directory: true, multiple: false, title });
    return typeof picked === "string" ? picked : null;
  },
  status: (root, choice) => call("model_status", { root, choice }, parseModelStatus),
  autostart: (root) => call("model_autostart", { root }, (v) => (typeof v === "string" ? v : null)),
  catalog: () => call("model_catalog", {}, parseCatalog),
  recommend: () => call("model_recommend", {}, parseRecommend),
  pull: (root, tag, acceptLicence) => call("model_pull", { root, tag, acceptLicence }, nothing),
  pullCancel: () => call("model_pull_cancel", {}, yes),
  prepare: (root, tag) => call("model_prepare", { root, tag }, parsePrepare),
  use: (root, choice) => call("model_use", { root, choice }, nothing),
  setEndpointKey: (url, key) => call("endpoint_key_set", { url, key }, nothing),
  openLink: (url) => call("assistant_open_link", { url }, nothing),
  guideSearch: (root, question) => call("guide_search", { root, question }, parseGuideSources),
  autopilotStart: (root, args) =>
    call("autopilot_start", { root, args }, (v) => {
      if (typeof v !== "number") throw new Error("autopilot_start: expected a run id");
      return v;
    }),
  autopilotDecide: (batch, decision) => call("autopilot_decide", { batch, decision }, yes),
  autopilotCancel: () => call("autopilot_cancel", {}, yes),
  onPull: (cb) => listen<unknown>(PULL_EVENT, (e) => cb(parsePullPayload(e.payload))),
  onAutopilot: (cb) => listen<unknown>(AUTOPILOT_EVENT, (e) => cb(parseAutopilotPayload(e.payload))),
};

let current: AssistantBridge = tauriAssistantBridge;

/** Replaces the implementation (tests). */
export function setAssistantBridge(next: AssistantBridge): void {
  current = next;
}

/** Delegating handle so importers keep working after `setAssistantBridge`. */
export const assistantBridge: AssistantBridge = {
  status: (...a) => current.status(...a),
  autostart: (...a) => current.autostart(...a),
  catalog: () => current.catalog(),
  recommend: () => current.recommend(),
  pull: (...a) => current.pull(...a),
  pullCancel: () => current.pullCancel(),
  prepare: (...a) => current.prepare(...a),
  use: (...a) => current.use(...a),
  setEndpointKey: (...a) => current.setEndpointKey(...a),
  setStore: (...a) => current.setStore(...a),
  pickFolder: (...a) => current.pickFolder(...a),
  openLink: (...a) => current.openLink(...a),
  guideSearch: (...a) => current.guideSearch(...a),
  autopilotStart: (...a) => current.autopilotStart(...a),
  autopilotDecide: (...a) => current.autopilotDecide(...a),
  autopilotCancel: () => current.autopilotCancel(),
  onPull: (...a) => current.onPull(...a),
  onAutopilot: (...a) => current.onAutopilot(...a),
};
