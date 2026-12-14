// State and actions of the integrated terminal.
//
// This is the human's shell. The agent has NO access to it: nothing here is reachable from the
// agent, the toolhost or the MCP server, and no agent tool is allowed to call a `pty_*`
// command. The agent only acts through the allowlisted tool layer (CLAUDE.md, rule 4).

import { showBottomPanel, layoutStore, toggleBottom } from "../../core/layout.ts";
import { createStore, useStore } from "../../core/store.ts";
import { getProjectRoot, projectStore } from "../project/api.ts";
import { getSettings } from "../settings/api.ts";
import { ptyBridge } from "./bridge.ts";
import type { ProfileInfo, PtyExit, PtyOutput } from "./bridge.ts";
import { disposeTerm, ensureTerm, getTermSize, setTermOptions, terminalTheme, writeToTerm, allTermKeys } from "./instances.ts";

export const TERMINAL_PANEL_ID = "terminal";

export type TerminalStatus = "starting" | "running" | "exited" | "failed";

export interface TerminalEntry {
  /** UI key, stable for the life of the tab. */
  key: string;
  /** Backend session id, once started. */
  sessionId: string | null;
  title: string;
  profile: string;
  status: TerminalStatus;
  exitCode: number | null;
  error: string | null;
  /** The folder the shell was started in: the project root, or null when no project was open. */
  cwd: string | null;
  /** Something was typed into it. */
  typed: boolean;
}

export interface TerminalState {
  tabs: TerminalEntry[];
  activeKey: string | null;
  profiles: ProfileInfo[];
  /** The profile the "+" button opens. */
  profile: string;
}

const HOST = "host";

export const terminalStore = createStore<TerminalState>({ tabs: [], activeKey: null, profiles: [{ id: HOST, label: "Shell (host)" }], profile: HOST });

export function useTerminals(): TerminalState {
  return useStore(terminalStore);
}

let nextKey = 1;
/** Events that arrived before `spawn` returned (the session id is not mapped yet). */
const pending = new Map<string, Array<{ type: "output"; data: string } | { type: "exit"; code: number | null }>>();
/** Sessions the person closed; their late events are dropped. */
const closed = new Set<string>();

function update(key: string, patch: Partial<TerminalEntry>): void {
  terminalStore.set((s) => ({ ...s, tabs: s.tabs.map((t) => (t.key === key ? { ...t, ...patch } : t)) }));
}

function entryBySession(sessionId: string): TerminalEntry | undefined {
  return terminalStore.get().tabs.find((t) => t.sessionId === sessionId);
}

export function currentTermOptions() {
  const s = getSettings();
  return { fontFamily: s.editor_font_family, fontSize: s.editor_font_size, theme: terminalTheme() };
}

/** Re-applies fonts and colours to every open terminal (settings or theme changed). */
export function refreshTerminalOptions(): void {
  const options = currentTermOptions();
  for (const key of allTermKeys()) setTermOptions(key, options);
}

export async function loadProfiles(): Promise<void> {
  try {
    const profiles = await ptyBridge.profiles();
    if (profiles.length === 0) return;
    terminalStore.set((s) => ({ ...s, profiles, profile: profiles.some((p) => p.id === s.profile) ? s.profile : profiles[0]!.id }));
  } catch {
    /* keep the host-shell entry */
  }
}

let profilesLoaded: Promise<void> | null = null;

/** The profile list, read once: a terminal opened before the panel asked for it still knows the WSL distros. */
function ensureProfiles(): Promise<void> {
  return (profilesLoaded ??= loadProfiles());
}

export function chooseProfile(profile: string): void {
  terminalStore.set((s) => ({ ...s, profile }));
}

/**
 * The profile a new terminal uses. A project stored inside the engine gets a shell in that distro (its files are Linux
 * files and its tools live there), unless the user chose another WSL distro in the profile picker.
 */
function defaultProfile(state: TerminalState): string {
  const engine = projectStore.get().info?.engine;
  if (engine && !state.profile.startsWith("wsl:") && state.profiles.some((p) => p.id === `wsl:${engine.distro}`)) return `wsl:${engine.distro}`;
  return state.profile;
}

/** Opens a terminal in the project root (or the app's directory without a project). */
export async function newTerminal(profileId?: string): Promise<string> {
  const state = terminalStore.get();
  let profile = profileId ?? defaultProfile(state);
  const label = state.profiles.find((p) => p.id === profile)?.label ?? profile;
  const key = `term-${nextKey++}`;
  const entry: TerminalEntry = { key, sessionId: null, title: label, profile, status: "starting", exitCode: null, error: null, cwd: getProjectRoot(), typed: false };
  terminalStore.set((s) => ({ ...s, tabs: [...s.tabs, entry], activeKey: key }));

  ensureTerm(key, currentTermOptions(), {
    onData: (data) => {
      // Escape sequences are the shell's own queries (cursor position) answered by xterm, not the person typing.
      if (!data.startsWith("\x1b")) update(key, { typed: true });
      const id = terminalStore.get().tabs.find((t) => t.key === key)?.sessionId;
      if (id) void ptyBridge.write(id, data).catch(() => undefined);
    },
    onResize: (cols, rows) => {
      const id = terminalStore.get().tabs.find((t) => t.key === key)?.sessionId;
      if (id) void ptyBridge.resize(id, cols, rows).catch(() => undefined);
    },
  });

  try {
    if (!profileId) {
      // The WSL distros are known once the profile list is read; a project inside the engine gets its shell.
      await ensureProfiles();
      const better = defaultProfile(terminalStore.get());
      if (better !== profile) {
        profile = better;
        update(key, { profile, title: terminalStore.get().profiles.find((p) => p.id === profile)?.label ?? profile });
      }
    }
    const size = getTermSize(key) ?? { cols: 80, rows: 24 };
    const spawned = await ptyBridge.spawn(profile, getProjectRoot(), size.cols, size.rows);
    if (!terminalStore.get().tabs.some((t) => t.key === key)) {
      // Closed while starting.
      void ptyBridge.kill(spawned.id).catch(() => undefined);
      return key;
    }
    update(key, { sessionId: spawned.id, title: uniqueTitle(spawned.title, key), status: "running" });
    // The tab may have been resized while the session started.
    const now = getTermSize(key);
    if (now && (now.cols !== size.cols || now.rows !== size.rows)) void ptyBridge.resize(spawned.id, now.cols, now.rows).catch(() => undefined);
    for (const event of pending.get(spawned.id) ?? []) {
      if (event.type === "output") writeToTerm(key, event.data);
      else handleExitFor(key, event.code);
    }
    pending.delete(spawned.id);
  } catch (e) {
    const message = e instanceof Error ? e.message : String(e);
    update(key, { status: "failed", error: message });
    writeToTerm(key, `\x1b[31mCould not start the terminal: ${message}\x1b[0m\r\n`);
  }
  return key;
}

/** "powershell", then "powershell 2", "powershell 3": tabs of the same shell can be told apart. */
function uniqueTitle(base: string, key: string): string {
  const taken = new Set(terminalStore.get().tabs.filter((t) => t.key !== key).map((t) => t.title));
  if (!taken.has(base)) return base;
  let n = 2;
  while (taken.has(`${base} ${n}`)) n++;
  return `${base} ${n}`;
}

function handleExitFor(key: string, code: number | null): void {
  update(key, { status: "exited", exitCode: code });
  writeToTerm(key, `\r\n\x1b[2m[process exited${code === null ? "" : ` with code ${code}`}]\x1b[0m\r\n`);
}

export function handleOutput(e: PtyOutput): void {
  if (closed.has(e.id)) return;
  const entry = entryBySession(e.id);
  if (entry) {
    writeToTerm(entry.key, e.data);
    return;
  }
  const list = pending.get(e.id) ?? [];
  list.push({ type: "output", data: e.data });
  pending.set(e.id, list);
  // A session that never gets mapped must not grow without bound.
  if (pending.size > 20) pending.delete(pending.keys().next().value as string);
}

export function handleExit(e: PtyExit): void {
  if (closed.has(e.id)) return;
  const entry = entryBySession(e.id);
  if (entry) {
    handleExitFor(entry.key, e.code);
    return;
  }
  const list = pending.get(e.id) ?? [];
  list.push({ type: "exit", code: e.code });
  pending.set(e.id, list);
}

export function selectTerminal(key: string): void {
  if (terminalStore.get().tabs.some((t) => t.key === key)) terminalStore.set((s) => ({ ...s, activeKey: key }));
}

/** Ends the session (its whole process tree) and removes the tab. */
export function closeTerminal(key: string): void {
  const state = terminalStore.get();
  const index = state.tabs.findIndex((t) => t.key === key);
  if (index < 0) return;
  const entry = state.tabs[index]!;
  const tabs = state.tabs.filter((t) => t.key !== key);
  const activeKey = state.activeKey === key ? (tabs[index] ?? tabs[index - 1] ?? null)?.key ?? null : state.activeKey;
  terminalStore.set({ ...state, tabs, activeKey });
  if (entry.sessionId) {
    closed.add(entry.sessionId);
    void ptyBridge.kill(entry.sessionId).catch(() => undefined);
  }
  disposeTerm(key);
}

/** Replaces an ended terminal with a fresh one of the same profile. */
export async function restartTerminal(key: string): Promise<void> {
  const entry = terminalStore.get().tabs.find((t) => t.key === key);
  if (!entry) return;
  closeTerminal(key);
  await newTerminal(entry.profile);
}

/** Makes sure the panel has a terminal (the first time it is shown). */
export async function ensureTerminal(): Promise<void> {
  if (terminalStore.get().tabs.length === 0) await newTerminal();
}

/**
 * A project opened after the terminal's first shell was started (the panel was already showing): that shell is in no
 * project and untouched, so it is replaced by one in the project (inside the engine for an engine project).
 */
export async function adoptProject(): Promise<void> {
  const { tabs } = terminalStore.get();
  const only = tabs[0];
  if (!getProjectRoot() || tabs.length !== 1 || !only || only.cwd !== null || only.typed) return;
  closeTerminal(only.key);
  await newTerminal();
}

export function showTerminal(): void {
  showBottomPanel(TERMINAL_PANEL_ID);
}

/** Ctrl+`: reveals the terminal, or hides the panel when the terminal is already showing. */
export function toggleTerminal(): void {
  const { bottomOpen, bottomPanel } = layoutStore.get();
  if (bottomOpen && bottomPanel === TERMINAL_PANEL_ID) toggleBottom();
  else showTerminal();
}

export async function openNewTerminal(): Promise<void> {
  showTerminal();
  await newTerminal();
}

/** Ends every backend session left from an earlier page load. */
export async function resetSessions(): Promise<void> {
  try {
    await ptyBridge.killAll();
  } catch {
    /* nothing to clean up */
  }
}

/** Test helper. */
export function resetTerminalState(): void {
  for (const key of allTermKeys()) disposeTerm(key);
  terminalStore.set({ tabs: [], activeKey: null, profiles: [{ id: HOST, label: "Shell (host)" }], profile: HOST });
  pending.clear();
  closed.clear();
  profilesLoaded = null;
}
