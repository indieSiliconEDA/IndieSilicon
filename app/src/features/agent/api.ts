// Public API of the agent feature: the conversation store and the actions on it. It imports
// no React components and no Monaco, so other features and tests can use it in jsdom.
//
//   askAgent(text)        send a message (opens the panel; keeps it as a draft without a key)
//   explainProblem(p)     "Explain this" for a Problems entry
//   explainRun(record)    "Explain this" for a failed run

import { pathKey, resolveAgainst } from "../../core/paths.ts";
import { showActivity } from "../../core/layout.ts";
import { createStore, useStore } from "../../core/store.ts";
import { tabsStore } from "../../core/tabs.ts";
import type { RunRecord } from "../../ipc/index.ts";
import { tabIdFor } from "../editor/api.ts";
import type { Problem } from "../problems/api.ts";
import { getProjectRoot, refreshTree } from "../project/api.ts";
import { runsStore } from "../runs/api.ts";
import { addSources, clearSources, runAutopilotFromChat, setStatusChoice } from "../assistant/api.ts";
import { agentBridge } from "./bridge.ts";
import { initialState, itemsFromMessages, patchEdit, findEdit, nextItemId, reduceEvent } from "./chat.ts";
import type { AgentState, EditItem } from "./chat.ts";
import { explainProblemMessage, explainRunMessage } from "./explain.ts";
import type { ModelChoice } from "../assistant/types.ts";
import type { AgentPayload, AppliedEdit, ChatSummary, RequestPreview } from "./types.ts";

export const ACTIVITY_ID = "agent";

export const agentStore = createStore<AgentState>(initialState());

/** The text in the message box. Kept here so "Explain this" can prefill it. */
export const draftStore = createStore<string>("");

// ---- chat tabs ----
// `agentStore` and `draftStore` always hold the active tab; the others wait in `saved`.

export interface ChatTab {
  id: string;
  /** This tab's own model; null follows the project's or the app-wide choice. */
  choice: ModelChoice | null;
}

interface ChatTabs {
  tabs: ChatTab[];
  active: string;
  saved: Record<string, { state: AgentState; draft: string }>;
}

const FIRST_TAB = "main";
export const chatTabsStore = createStore<ChatTabs>({ tabs: [{ id: FIRST_TAB, choice: null }], active: FIRST_TAB, saved: {} });

const activeTab = (): string => chatTabsStore.get().active;

export function useChatTabs(): ChatTabs {
  return useStore(chatTabsStore);
}


/** Sets the current tab's model (null: the project's or the app-wide choice). */
export async function setTabModel(choice: ModelChoice | null): Promise<void> {
  const id = activeTab();
  try {
    await agentBridge.setModel(id, choice);
    chatTabsStore.set((t) => ({ ...t, tabs: t.tabs.map((x) => (x.id === id ? { ...x, choice } : x)) }));
    setStatusChoice(choice);
    await refreshStatus();
  } catch (e) {
    addNotice("error", message(e));
  }
}

/** The model picker saved a new default: the current chat answers with it, not its own earlier pick. */
export async function followDefaultModel(): Promise<void> {
  const t = chatTabsStore.get();
  if (t.tabs.find((x) => x.id === t.active)?.choice) await setTabModel(null);
}

// ---- saved chats (ADR-019) ----
// Rust saves each chat in the project's `.indie/chats/` after every completed turn.

interface ChatHistory {
  /** The history list replaces the chat while it is shown. */
  open: boolean;
  /** Null while loading. */
  list: ChatSummary[] | null;
  error: string | null;
}

export const chatHistoryStore = createStore<ChatHistory>({ open: false, list: null, error: null });

export function useChatHistory(): ChatHistory {
  return useStore(chatHistoryStore);
}

export async function refreshChatHistory(): Promise<void> {
  const root = getProjectRoot();
  if (!root) {
    chatHistoryStore.set((h) => ({ ...h, list: [], error: null }));
    return;
  }
  try {
    const list = await agentBridge.chats(root);
    chatHistoryStore.set((h) => ({ ...h, list, error: null }));
  } catch (e) {
    chatHistoryStore.set((h) => ({ ...h, list: h.list ?? [], error: message(e) }));
  }
}

export function showChatHistory(open: boolean): void {
  chatHistoryStore.set((h) => ({ ...h, open, error: null }));
  if (open) void refreshChatHistory();
}

/** Continues a saved chat in place of the current one (which stays in the history). Refused while
 * an answer is still coming. */
export async function openSavedChat(id: string): Promise<void> {
  const root = getProjectRoot();
  if (!root) return;
  if (agentStore.get().busy) {
    chatHistoryStore.set((h) => ({ ...h, error: "The assistant is still answering: stop it first." }));
    return;
  }
  try {
    const r = await agentBridge.openChat(root, activeTab(), id);
    if (r.kind === "opened") agentStore.set((s) => ({ ...s, items: itemsFromMessages(r.chat.messages) }));
    chatHistoryStore.set((h) => ({ ...h, open: false }));
  } catch (e) {
    chatHistoryStore.set((h) => ({ ...h, error: message(e) }));
  }
}

/** Deletes a saved chat. A tab that has it open keeps its messages but no longer saves them. */
export async function deleteSavedChat(id: string): Promise<void> {
  const root = getProjectRoot();
  if (!root) return;
  try {
    await agentBridge.deleteChat(root, id);
    chatHistoryStore.set((h) => ({ ...h, list: (h.list ?? []).filter((c) => c.id !== id) }));
  } catch (e) {
    chatHistoryStore.set((h) => ({ ...h, error: message(e) }));
  }
}

export function useAgent<S>(select: (s: AgentState) => S): S {
  return useStore(agentStore, select);
}

export function useDraft(): string {
  return useStore(draftStore);
}

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

function addNotice(level: "info" | "error", text: string): void {
  agentStore.set((s) => ({ ...s, items: [...s.items, { kind: "notice", id: nextItemId("n"), level, text }] }));
}

// ---- events and status ----

export function handleAgentPayload(payload: AgentPayload): void {
  const session = payload.session ?? FIRST_TAB;
  if (session !== activeTab()) {
    // A tab in the background keeps answering; its events wait in its saved state.
    chatTabsStore.set((t) => {
      if (!t.tabs.some((x) => x.id === session)) return t;
      const kept = t.saved[session] ?? { state: initialState(), draft: "" };
      return { ...t, saved: { ...t.saved, [session]: { ...kept, state: reduceEvent(kept.state, payload) } } };
    });
    return;
  }
  if (payload.event.type === "guide_sources" && payload.turn >= agentStore.get().minTurn) addSources(payload.event.sources);
  agentStore.set((s) => reduceEvent(s, payload));
}

/** Asks Rust whether a key is configured (never the key itself). */
export async function refreshStatus(): Promise<void> {
  try {
    const status = await agentBridge.status(getProjectRoot(), activeTab());
    agentStore.set((s) => ({ ...s, status, statusError: null }));
  } catch (e) {
    agentStore.set((s) => ({ ...s, statusError: message(e) }));
  }
}

// ---- sending ----

/** Sends `text` as the next message. Resolves when the turn has started (not when it ends). */
export async function sendMessage(text: string): Promise<void> {
  const trimmed = text.trim();
  const root = getProjectRoot();
  const state = agentStore.get();
  if (!trimmed || state.busy) return;
  if (!root) {
    addNotice("error", "Open a project first: the assistant works on the files of the open project.");
    return;
  }
  const autopilot = /^\/autopilot(?:\s+|$)/i.exec(trimmed);
  if (autopilot) return startAutopilot(trimmed, trimmed.slice(autopilot[0].length).trim());
  agentStore.set((s) => ({
    ...s,
    busy: true,
    turn: null,
    items: [...s.items.map((i) => (i.kind === "assistant" && i.streaming ? { ...i, streaming: false } : i)), { kind: "user", id: nextItemId("u"), text: trimmed }],
  }));
  try {
    await agentBridge.send(root, trimmed, activeTab());
  } catch (e) {
    // The turn never started, so no terminal event will arrive.
    agentStore.set((s) => ({ ...s, busy: false }));
    addNotice("error", message(e));
    void refreshStatus();
  }
}

/** The chat's slash commands, for the completion hint above the message box. */
export const SLASH_COMMANDS = [{ name: "/autopilot", hint: "build a whole design" }] as const;

/** The command `draft` is the unfinished start of ("/", "/aut"), or null once it is complete or text follows. */
export function slashSuggestion(draft: string): (typeof SLASH_COMMANDS)[number] | null {
  const typed = draft.trimStart().toLowerCase();
  if (!typed.startsWith("/") || /\s/.test(typed)) return null;
  return SLASH_COMMANDS.find((c) => c.name.startsWith(typed) && c.name !== typed) ?? null;
}

/** `/autopilot <what to build>` (ADR-020): starts an Autopilot run; nothing goes to the chat model. */
async function startAutopilot(text: string, prompt: string): Promise<void> {
  if (!prompt) {
    addNotice("error", "Write what to build after /autopilot, for example: /autopilot a UART transmitter, 8N1.");
    return;
  }
  agentStore.set((s) => ({ ...s, items: [...s.items, { kind: "user", id: nextItemId("u"), text }] }));
  const why = await runAutopilotFromChat(prompt);
  if (why) addNotice("error", `Autopilot did not start: ${why}`);
  else addNotice("info", "Autopilot started in the Autopilot tab. You approve each file it writes.");
}

/** Sends from the message box. */
export async function sendDraft(): Promise<void> {
  const text = draftStore.get();
  if (!text.trim() || agentStore.get().busy) return;
  draftStore.set("");
  await sendMessage(text);
}

/** Stops the running turn (and any tool it started; the core kills the process tree). */
export async function stopTurn(): Promise<void> {
  try {
    await agentBridge.cancel(activeTab());
  } catch (e) {
    addNotice("error", message(e));
  }
}

/** Starts a new conversation: stops the turn, forgets the history and pending proposals. */
export async function resetChat(): Promise<void> {
  try {
    const minTurn = await agentBridge.reset(activeTab());
    clearSources();
    agentStore.set((s) => ({ ...initialState(), minTurn, status: s.status, statusError: s.statusError }));
  } catch (e) {
    addNotice("error", message(e));
  }
}

/** A new, empty chat on the page: the history list closes, the current chat stays saved in it. */
export function startNewChat(): Promise<void> {
  showChatHistory(false);
  return resetChat();
}

/** Opens the panel and sends `text`; without a configured key it is left in the message box. */
export async function askAgent(text: string): Promise<void> {
  showActivity("right", ACTIVITY_ID);
  const { status } = agentStore.get();
  if (status && !status.configured) {
    draftStore.set(text);
    return;
  }
  await sendMessage(text);
}

export function explainProblem(problem: Problem): Promise<void> {
  const record = runsStore.get().latest[problem.op];
  return askAgent(explainProblemMessage(problem, record, getProjectRoot()));
}

export function explainRun(record: RunRecord): Promise<void> {
  return askAgent(explainRunMessage(record));
}

/** The most recent finished run, when it did not pass and was not just cancelled. */
export function failedRun(): RunRecord | null {
  const record = runsStore.get().last?.record;
  if (!record || record.ok || record.commands.some((c) => c.cancelled)) return null;
  return record;
}

export function useFailedRun(): RunRecord | null {
  return useStore(runsStore, () => failedRun());
}

// ---- privacy: what will be sent ----

export function previewRequest(text: string): Promise<RequestPreview> {
  const root = getProjectRoot();
  if (!root) return Promise.reject(new Error("no project is open"));
  return agentBridge.preview(root, text, activeTab());
}

// ---- edits ----

type AppliedListener = (applied: AppliedEdit) => void;
const appliedListeners = new Set<AppliedListener>();

/** Called after an edit was written to disk (the editor refreshes an open tab). */
export function onEditApplied(cb: AppliedListener): () => void {
  appliedListeners.add(cb);
  return () => appliedListeners.delete(cb);
}

/** The file has unsaved changes in an editor tab; applying would overwrite them. */
function hasUnsavedChanges(path: string): boolean {
  const root = getProjectRoot();
  if (!root) return false;
  const id = tabIdFor(pathKey(resolveAgainst(root, path)));
  return !!tabsStore.get().dirty[id];
}

/** Applies a proposal after the person approved it. Stale proposals are refused by Rust. */
export async function applyEdit(editId: string): Promise<void> {
  const edit = findEdit(agentStore.get(), editId);
  if (!edit || edit.status !== "pending") return;
  if (hasUnsavedChanges(edit.path)) {
    agentStore.set((s) => patchEdit(s, editId, { error: `${edit.path} has unsaved changes in the editor. Save or revert them, then apply again.` }));
    return;
  }
  agentStore.set((s) => patchEdit(s, editId, { status: "applying", error: undefined }));
  try {
    const applied = await agentBridge.applyEdit(editId, activeTab());
    agentStore.set((s) => patchEdit(s, editId, { status: "applied", error: undefined, stale: false }));
    for (const l of [...appliedListeners]) l(applied);
    void refreshTree();
  } catch (e) {
    const text = message(e);
    agentStore.set((s) => patchEdit(s, editId, { status: "pending", error: text, stale: /changed since/.test(text) }));
  }
}

export async function rejectEdit(editId: string): Promise<void> {
  const edit = findEdit(agentStore.get(), editId);
  if (!edit || edit.status === "applied" || edit.status === "applying") return;
  try {
    await agentBridge.rejectEdit(editId, activeTab());
  } catch {
    // Already gone on the Rust side (superseded or reset): the card still closes.
  }
  agentStore.set((s) => patchEdit(s, editId, { status: "rejected", error: undefined }));
}

export function useEdit(id: string): EditItem | undefined {
  return useStore(agentStore, (s) => findEdit(s, id));
}

/** Test helper. */
export function resetAgentState(): void {
  agentStore.set(initialState());
  draftStore.set("");
  chatTabsStore.set({ tabs: [{ id: FIRST_TAB, choice: null }], active: FIRST_TAB, saved: {} });
  chatHistoryStore.set({ open: false, list: null, error: null });
}
