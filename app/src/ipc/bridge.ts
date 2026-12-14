// The only module that talks to Tauri. UI code calls `api.*`; tests swap the
// implementation with `setApi`. Every response and event is validated by `parse.ts`.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

import {
  parseDockRuns,
  parseDoctorReport,
  parseMissingTops,
  parseProjectInfo,
  parseProjectSummary,
  parseRecentProjects,
  parseRunEventPayload,
  parseRunFinishedPayload,
  parseRunLog,
  parseRunRecord,
  parseTemplates,
  parseTree,
} from "./parse.ts";
import type {
  DockRun,
  DoctorReport,
  MissingTop,
  OpName,
  ProjectInfo,
  ProjectSummary,
  RecentProject,
  RunEventPayload,
  RunFinishedPayload,
  RunLog,
  RunRecord,
  TemplateInfo,
  TreeNode,
} from "./types.ts";

export type Unlisten = () => void;

export interface IndieApi {
  /** Opens the project containing `dir` (nearest `indie.toml` upwards). */
  openProject(dir: string): Promise<ProjectInfo>;
  /** Creates `<parent>/<name>` from a template and opens it. */
  newProject(parent: string, name: string, template: string): Promise<ProjectInfo>;
  listTemplates(): Promise<TemplateInfo[]>;
  projectTree(): Promise<TreeNode[]>;
  /** `path` is absolute inside the project, or relative to its root. */
  readFile(path: string): Promise<string>;
  /** For the human's editor only. The agent never writes through this. */
  writeFile(path: string, contents: string): Promise<void>;
  /** Explorer: an empty file or folder (never overwrites). */
  createEntry(path: string, dir: boolean): Promise<void>;
  /** Explorer: rename or move inside the project (never overwrites). */
  renameEntry(from: string, to: string): Promise<void>;
  /** Explorer: delete a file or folder, after the person confirmed. */
  deleteEntry(path: string): Promise<void>;
  /** Makes the module in `path` the design top or the testbench top; returns the reopened project. */
  /** `module` picks one of several modules in the file (default: the first). */
  setTopModule(path: string, role: "design" | "testbench", module?: string): Promise<ProjectInfo>;
  /** Top modules in indie.toml that the sources no longer declare (re-reads the files). */
  missingTops(): Promise<MissingTop[]>;
  /**
   * Runs an operation. `runId` is chosen by the caller so it can cancel before this
   * resolves. Rejects when the operation could not run at all.
   */
  runOp(op: OpName, runId: string): Promise<RunRecord>;
  /** False when the run had already finished. */
  cancelOp(runId: string): Promise<boolean>;
  doctor(): Promise<DoctorReport>;
  /** The recent-projects list (an app preference), newest first. Folders that are gone are left out. */
  recentProjects(): Promise<RecentProject[]>;
  recentAdd(path: string): Promise<void>;
  recentRemove(path: string): Promise<void>;
  /** The same facts as `indie info --json` for the project at `root`. */
  projectSummary(root: string): Promise<ProjectSummary>;
  onRunEvent(cb: (payload: RunEventPayload) => void): Promise<Unlisten>;
  onRunFinished(cb: (payload: RunFinishedPayload) => void): Promise<Unlisten>;
  /** Native folder picker. Resolves to null when the user cancels. */
  pickDirectory(title: string): Promise<string | null>;
}

export const RUN_EVENT = "indie:run-event";
export const RUN_FINISHED = "indie:run-finished";

function errorMessage(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

async function call<T>(cmd: string, args: Record<string, unknown>, parse: (v: unknown) => T): Promise<T> {
  let raw: unknown;
  try {
    raw = await invoke(cmd, args);
  } catch (e) {
    // Tauri rejects with the string the Rust command returned.
    throw new Error(errorMessage(e));
  }
  return parse(raw);
}

export const tauriApi: IndieApi = {
  openProject: (dir) => call("open_project", { dir }, parseProjectInfo),
  newProject: (parent, name, template) => call("new_project", { parent, name, template }, parseProjectInfo),
  listTemplates: () => call("list_templates", {}, parseTemplates),
  projectTree: () => call("project_tree", {}, parseTree),
  readFile: (path) =>
    call("read_file", { path }, (v) => {
      if (typeof v !== "string") throw new Error("read_file: expected a string");
      return v;
    }),
  writeFile: (path, contents) => call("write_file", { path, contents }, () => undefined),
  createEntry: (path, dir) => call("fs_create", { path, dir }, () => undefined),
  renameEntry: (from, to) => call("fs_rename", { from, to }, () => undefined),
  deleteEntry: (path) => call("fs_delete", { path }, () => undefined),
  setTopModule: (path, role, module) => call("set_top_module", { path, role, module: module ?? null }, parseProjectInfo),
  missingTops: () => call("missing_tops", {}, parseMissingTops),
  runOp: (op, runId) => call("run_op", { op, runId }, (v) => parseRunRecord(v)),
  cancelOp: (runId) => call("cancel_op", { runId }, (v) => v === true),
  doctor: () => call("doctor", {}, parseDoctorReport),
  recentProjects: () => call("recent_projects", {}, parseRecentProjects),
  recentAdd: (path) => call("recent_add", { path }, () => undefined),
  recentRemove: (path) => call("recent_remove", { path }, () => undefined),
  projectSummary: (root) => call("project_summary", { root }, parseProjectSummary),
  onRunEvent: (cb) => listen<unknown>(RUN_EVENT, (e) => cb(parseRunEventPayload(e.payload))),
  onRunFinished: (cb) => listen<unknown>(RUN_FINISHED, (e) => cb(parseRunFinishedPayload(e.payload))),
  pickDirectory: async (title) => {
    const picked = await open({ directory: true, multiple: false, title });
    return typeof picked === "string" ? picked : null;
  },
};

/**
 * The dock's two reads of `runs/`. A separate object from `IndieApi` so the many `IndieApi` test
 * doubles stay unchanged; tests replace it with `setDockApi`.
 */
export interface DockApi {
  /** The newest `limit` runs of every operation, newest first. */
  runsList(root: string, limit: number): Promise<DockRun[]>;
  /** The end (at most `maxBytes`) of one past run's log; `name` is `DockRun.name`, not `DockRun.id`. */
  runLog(root: string, op: string, name: string, maxBytes: number): Promise<RunLog>;
}

export const tauriDockApi: DockApi = {
  runsList: (root, limit) => call("runs_list", { root, limit }, parseDockRuns),
  runLog: (root, op, name, maxBytes) => call("run_log", { root, op, id: name, maxBytes }, parseRunLog),
};

let currentDock: DockApi = tauriDockApi;

export function setDockApi(next: DockApi): void {
  currentDock = next;
}

export const dockApi: DockApi = {
  runsList: (...a) => currentDock.runsList(...a),
  runLog: (...a) => currentDock.runLog(...a),
};

/**
 * The "Engine files" browser: where it starts, and a folder picker that opens there. A separate object (like
 * `DockApi`) so the many `IndieApi` test doubles stay unchanged; tests replace it with `setEngineApi`.
 */
export interface EngineApi {
  /** The engine user's home as a Windows path (`\\wsl.localhost\<distro>\home\<user>`), or null when there is no engine. */
  filesDir(): Promise<string | null>;
  /** Native folder picker that starts in `startAt`. Resolves to null when the user cancels. */
  pickDirectory(title: string, startAt: string): Promise<string | null>;
}

export const tauriEngineApi: EngineApi = {
  filesDir: () => call("engine_files_dir", {}, (v) => (typeof v === "string" && v ? v : null)),
  pickDirectory: async (title, startAt) => {
    const picked = await open({ directory: true, multiple: false, title, defaultPath: startAt });
    return typeof picked === "string" ? picked : null;
  },
};

let currentEngine: EngineApi = tauriEngineApi;

export function setEngineApi(next: EngineApi): void {
  currentEngine = next;
}

export const engineApi: EngineApi = {
  filesDir: () => currentEngine.filesDir(),
  pickDirectory: (...a) => currentEngine.pickDirectory(...a),
};

/** True inside the Tauri webview, false in a plain browser (`npm run dev` alone). */
export function inTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

let current: IndieApi = tauriApi;

/** Replaces the implementation (tests, or a browser-only mock). */
export function setApi(next: IndieApi): void {
  current = next;
}

/** Delegating handle so importers keep working after `setApi`. */
export const api: IndieApi = {
  openProject: (...a) => current.openProject(...a),
  newProject: (...a) => current.newProject(...a),
  listTemplates: () => current.listTemplates(),
  projectTree: () => current.projectTree(),
  readFile: (...a) => current.readFile(...a),
  writeFile: (...a) => current.writeFile(...a),
  createEntry: (...a) => current.createEntry(...a),
  renameEntry: (...a) => current.renameEntry(...a),
  deleteEntry: (...a) => current.deleteEntry(...a),
  setTopModule: (...a) => current.setTopModule(...a),
  missingTops: () => current.missingTops(),
  runOp: (...a) => current.runOp(...a),
  cancelOp: (...a) => current.cancelOp(...a),
  doctor: () => current.doctor(),
  recentProjects: () => current.recentProjects(),
  recentAdd: (...a) => current.recentAdd(...a),
  recentRemove: (...a) => current.recentRemove(...a),
  projectSummary: (...a) => current.projectSummary(...a),
  onRunEvent: (...a) => current.onRunEvent(...a),
  onRunFinished: (...a) => current.onRunFinished(...a),
  pickDirectory: (...a) => current.pickDirectory(...a),
};
