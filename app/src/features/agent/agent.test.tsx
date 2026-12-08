// The AI panel against a fake bridge (no Tauri, no Monaco, no network). The fixtures are the
// JSON that the Rust side writes (`agent.rs` checks them), so the parsers cannot drift.

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { layoutStore } from "../../core/layout.ts";
import { tabsStore } from "../../core/tabs.ts";
import { setApi } from "../../ipc/index.ts";
import type { IndieApi, RunRecord } from "../../ipc/index.ts";
import { resetEditorState } from "../editor/api.ts";
import { collectProblems } from "../problems/api.ts";
import { projectStore } from "../project/api.ts";
import { runsStore } from "../runs/api.ts";
import { forgetEndpoint, modelStore, rememberEndpoint, resetAssistantState, runStore } from "../assistant/api.ts";
import { setAssistantBridge } from "../assistant/bridge.ts";
import type { AssistantBridge } from "../assistant/bridge.ts";
import { parseModelStatus } from "../assistant/parse.ts";
import { AgentPanel } from "./AgentPanel.tsx";
import { setAgentBridge } from "./bridge.ts";
import type { AgentBridge } from "./bridge.ts";
import { initialState, itemsFromMessages, reduceEvent } from "./chat.ts";
import type { EditItem, ToolItem } from "./chat.ts";
import { explainProblemMessage, explainRunMessage, runIdOf } from "./explain.ts";
import { parseMarkdown } from "./markdown.ts";
import { Markdown } from "./markdown.tsx";
import { parseAgentEvent, parseAgentPayload, parseAgentStatus, parseApplied, parseChats, parseOpenedChat, parsePreview } from "./parse.ts";
import type { AgentEvent, AgentPayload, AgentStatus, RequestPreview } from "./types.ts";
import {
  agentStore,
  applyEdit,
  askAgent,
  draftStore,
  explainProblem,
  explainRun,
  handleAgentPayload,
  onEditApplied,
  rejectEdit,
  resetAgentState,
  resetChat,
  sendDraft,
  sendMessage,
  chatTabsStore,
  slashSuggestion,
  switchTab,
} from "./api.ts";

// Monaco cannot run in jsdom. The diff view is replaced by a stub that shows both sides.
vi.mock("./DiffView.tsx", () => ({
  default: (p: { path: string; original: string; modified: string; sideBySide: boolean }) => (
    <div data-testid="diff-stub" data-side-by-side={String(p.sideBySide)}>
      <pre data-testid="diff-original">{p.original}</pre>
      <pre data-testid="diff-modified">{p.modified}</pre>
    </div>
  ),
}));

const fixtures = import.meta.glob("./fixtures/*.json", { eager: true, import: "default" });
const modelFixtures = import.meta.glob("../assistant/fixtures/status_*.json", { eager: true, import: "default" });
const fixture = (name: string): unknown => {
  const v = fixtures[`./fixtures/${name}.json`];
  if (v === undefined) throw new Error(`missing fixture ${name}`);
  return v;
};

const ROOT = "C:/proj";
const CONFIGURED: AgentStatus = { configured: true, source: "keychain", model: "claude-sonnet-5-5" };
const MISSING: AgentStatus = { configured: false, source: null, model: "claude-sonnet-5-5" };

let ts = 1000;
const at = (turn: number, event: AgentEvent, ms = (ts += 10)): AgentPayload => ({ turn, ts_ms: ms, event });
const emit = (turn: number, event: AgentEvent, ms?: number) => act(() => handleAgentPayload(at(turn, event, ms)));

function fakeBridge(over: Partial<AgentBridge> = {}): AgentBridge {
  return {
    status: vi.fn(() => Promise.resolve(CONFIGURED)),
    send: vi.fn(() => Promise.resolve(1)),
    cancel: vi.fn(() => Promise.resolve(true)),
    reset: vi.fn(() => Promise.resolve(5)),
    preview: vi.fn(() => Promise.resolve(PREVIEW)),
    applyEdit: vi.fn((id: string) => Promise.resolve({ path: "rtl/counter.v", new_content: `applied ${id}` })),
    rejectEdit: vi.fn(() => Promise.resolve()),
    setModel: vi.fn(() => Promise.resolve()),
    close: vi.fn(() => Promise.resolve()),
    chats: vi.fn(() => Promise.resolve(parseChats(fixture("chats")))),
    openChat: vi.fn(() => Promise.resolve(parseOpenedChat(fixture("chat_opened")))),
    deleteChat: vi.fn(() => Promise.resolve()),
    onEvent: vi.fn(() => Promise.resolve(() => undefined)),
    ...over,
  };
}

const PREVIEW: RequestPreview = {
  request: {
    method: "POST",
    url: "https://api.anthropic.com/v1/messages",
    headers: { "x-api-key": "<redacted>", "anthropic-version": "2023-06-01" },
    body: { model: "claude-sonnet-5-5", messages: [{ role: "user" }], tools: [{}, {}, {}] },
  },
  context: "<project_context>latest sim failed</project_context>",
  history_messages: 0,
};

function fakeIndieApi(): IndieApi {
  return {
    openProject: vi.fn(),
    newProject: vi.fn(),
    listTemplates: vi.fn(),
    projectTree: vi.fn(() => Promise.resolve([])),
    readFile: vi.fn(),
    writeFile: vi.fn(),
    createEntry: vi.fn(() => Promise.resolve()),
    renameEntry: vi.fn(() => Promise.resolve()),
    deleteEntry: vi.fn(() => Promise.resolve()),
    setTopModule: vi.fn(() => Promise.reject(new Error("not in this test"))),
    missingTops: vi.fn(() => Promise.resolve([])),
    runOp: vi.fn(),
    cancelOp: vi.fn(),
    doctor: vi.fn(),
    onRunEvent: vi.fn(),
    onRunFinished: vi.fn(),
    pickDirectory: vi.fn(),
  } as unknown as IndieApi;
}

function simRecord(over: Partial<RunRecord> = {}): RunRecord {
  return {
    op: "sim",
    ok: false,
    summary: "FAIL: tb_counter",
    run_dir: `${ROOT}/runs/sim/20261126-183848`,
    started: "2026-11-26T10:00:00+00:00",
    duration_ms: 50,
    commands: [],
    diagnostics: [{ severity: "error", tool: "vvp", file: `${ROOT}/rtl/counter.v`, line: 15, column: 9, message: "count mismatch at t=40" }],
    metrics: {},
    artifacts: [],
    ...over,
  };
}

const proposal = (id = "edit-1", over: Partial<Extract<AgentEvent, { type: "edit_proposed" }>> = {}): AgentEvent => ({
  type: "edit_proposed",
  edit_id: id,
  tool_call_id: "t2",
  path: "rtl/counter.v",
  rationale: "The counter must step by one.",
  unified_diff: "--- a/rtl/counter.v\n+++ b/rtl/counter.v\n",
  original: "count + 2'd2",
  new_content: "count + 1'b1",
  is_new_file: false,
  ...over,
});

let bridge: AgentBridge;

beforeEach(() => {
  ts = 1000;
  bridge = fakeBridge();
  setAgentBridge(bridge);
  setApi(fakeIndieApi());
  resetAgentState();
  resetEditorState();
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
  projectStore.set({ info: { name: "counter", root: ROOT, top: "counter", backends: [] }, tree: [], loading: false, error: null });
  runsStore.set({ current: null, lines: [], dropped: 0, latest: {}, last: null });
  agentStore.set((s) => ({ ...s, status: CONFIGURED }));
});

afterEach(() => {
  cleanup();
  projectStore.set({ info: null, tree: [], loading: false, error: null });
});

describe("Rust fixtures parse into the TS types", () => {
  it("every event shape", () => {
    expect(parseAgentPayload(fixture("event_text"))).toMatchObject({ turn: 1, event: { type: "text_delta", text: "Hi" } });
    expect(parseAgentPayload(fixture("event_tool_started")).event).toMatchObject({ type: "tool_call_started", id: "t1", name: "read_file" });
    expect(parseAgentPayload(fixture("event_tool_result")).event).toMatchObject({ type: "tool_call_result", is_error: false, output: "module counter;" });
    expect(parseAgentPayload(fixture("event_usage")).event).toMatchObject({ type: "usage", usage: { input_tokens: 10, cache_read_input_tokens: 3 } });
    expect(parseAgentPayload(fixture("event_notice")).event).toMatchObject({ type: "notice", message: "cut off" });
    expect(parseAgentPayload(fixture("event_complete")).event.type).toBe("turn_complete");
    expect(parseAgentPayload(fixture("event_cancelled")).event.type).toBe("cancelled");
    expect(parseAgentPayload(fixture("event_error")).event).toMatchObject({ type: "error", message: "boom" });
    expect(parseAgentPayload(fixture("event_edit_proposed")).event).toMatchObject({ type: "edit_proposed", edit_id: "edit-1", is_new_file: false });
    expect(parseAgentPayload(fixture("event_edit_superseded")).event).toMatchObject({ type: "edit_superseded", edit_id: "edit-1" });
  });

  it("status and applied edit", () => {
    expect(parseAgentStatus(fixture("status_configured"))).toEqual({ configured: true, source: "environment", model: "claude-sonnet-5-5" });
    expect(parseAgentStatus(fixture("status_missing")).configured).toBe(false);
    expect(parseApplied(fixture("applied")).path).toBe("rtl/counter.v");
  });

  it("fails loudly on a shape it does not know", () => {
    expect(() => parseAgentEvent({ type: "teleport" })).toThrow(/unknown event/);
    expect(() => parseAgentEvent({ type: "text_delta" })).toThrow(/text/);
    expect(() => parseAgentStatus({ configured: true, source: "disk", model: "m" })).toThrow(/source/);
  });
});

describe("the event reducer", () => {
  const run = (events: AgentPayload[]) => events.reduce(reduceEvent, { ...initialState(), busy: true });

  it("coalesces streamed text into one assistant message and closes it with the turn", () => {
    const s = run([at(1, { type: "text_delta", text: "Hel" }), at(1, { type: "text_delta", text: "lo" })]);
    expect(s.items).toHaveLength(1);
    expect(s.items[0]).toMatchObject({ kind: "assistant", text: "Hello", streaming: true });
    const done = reduceEvent(s, at(1, { type: "turn_complete" }));
    expect(done.busy).toBe(false);
    expect(done.items[0]).toMatchObject({ streaming: false });
  });

  it("tracks a tool call from running to done with its duration", () => {
    const s = run([
      at(1, { type: "tool_call_started", id: "t1", name: "read_file", input: { path: "a.v" } }, 1000),
      at(1, { type: "tool_call_result", id: "t1", name: "read_file", output: "text", is_error: false }, 1350),
    ]);
    expect(s.items[0]).toMatchObject({ kind: "tool", status: "ok", durationMs: 350, output: "text" });
  });

  it("separates a tool that errored from a design that failed", () => {
    const s = run([
      at(1, { type: "tool_call_started", id: "a", name: "simulate", input: {} }, 1),
      at(1, { type: "tool_call_result", id: "a", name: "simulate", output: "[FAILED]", is_error: false, data: { ok: false } }, 2),
      at(1, { type: "tool_call_started", id: "b", name: "lint", input: {} }, 3),
      at(1, { type: "tool_call_result", id: "b", name: "lint", output: "verilator not found", is_error: true }, 4),
    ]);
    expect((s.items[0] as ToolItem).status).toBe("failed");
    expect((s.items[1] as ToolItem).status).toBe("error");
  });

  it("marks running tools stopped on cancel and adds a notice; an error ends the turn visibly", () => {
    const started = at(1, { type: "tool_call_started", id: "t", name: "simulate", input: {} });
    const cancelled = run([started, at(1, { type: "cancelled" })]);
    expect(cancelled.busy).toBe(false);
    expect((cancelled.items[0] as ToolItem).status).toBe("cancelled");
    expect(cancelled.items[1]).toMatchObject({ kind: "notice", text: "Stopped." });
    const failed = run([started, at(1, { type: "error", message: "boom" })]);
    expect(failed.items[1]).toMatchObject({ kind: "notice", level: "error", text: "boom" });
  });

  it("ignores events of a conversation that was reset", () => {
    const s = reduceEvent({ ...initialState(), minTurn: 5 }, at(4, { type: "text_delta", text: "late" }));
    expect(s.items).toEqual([]);
  });

  it("supersedes only a pending proposal and sums usage", () => {
    const s = run([
      at(1, proposal("edit-1")),
      at(1, { type: "edit_superseded", edit_id: "edit-1" }),
      at(1, { type: "usage", usage: { input_tokens: 10, output_tokens: 5, cache_read_input_tokens: 3 } }),
      at(1, { type: "usage", usage: { input_tokens: 1, output_tokens: 2 } }),
    ]);
    expect((s.items[0] as EditItem).status).toBe("superseded");
    expect(s.usage).toEqual({ input: 11, output: 7, cacheRead: 3 });
  });
});

describe("markdown", () => {
  it("parses headings, lists, code and paragraphs", () => {
    const blocks = parseMarkdown("# Title\n\nSome *text* here\nstill the same paragraph.\n\n- one\n- two\n\n1. first\n2. second\n\n```verilog\nassign a = b;\n```\n");
    expect(blocks.map((b) => b.type)).toEqual(["heading", "paragraph", "list", "list", "code"]);
    expect(blocks[1]).toMatchObject({ text: "Some *text* here still the same paragraph." });
    expect(blocks[3]).toMatchObject({ ordered: true, items: ["first", "second"] });
    expect(blocks[4]).toMatchObject({ lang: "verilog", text: "assign a = b;", open: false });
  });

  it("a code block has a Copy button that puts exactly that code on the clipboard", async () => {
    const written: string[] = [];
    Object.defineProperty(navigator, "clipboard", { value: { writeText: (t: string) => { written.push(t); return Promise.resolve(); } }, configurable: true });
    render(<Markdown text={["Try:", "```verilog", "assign a = b;", "```", "and", "```", "second", "```", ""].join(String.fromCharCode(10))} />);
    const buttons = screen.getAllByRole("button", { name: "Copy code" });
    expect(buttons).toHaveLength(2);
    await act(async () => fireEvent.click(buttons[0]!));
    expect(written).toEqual(["assign a = b;"]);
    expect(screen.getByText("Copied")).toBeTruthy();
  });

  it("renders a table as a table, not as one run-on paragraph", () => {
    const md = ["Results", "| Check | Status |", "|-------|:------:|", "| **Simulation** | ok \\| fine |", "| Lint |", "", "After."].join("\n");
    const blocks = parseMarkdown(md);
    expect(blocks.map((b) => b.type)).toEqual(["paragraph", "table", "paragraph"]);
    expect(blocks[1]).toMatchObject({ head: ["Check", "Status"], align: [null, "center"], rows: [["**Simulation**", "ok | fine"], ["Lint", ""]] });
    const { container } = render(<Markdown text={md} />);
    expect([...container.querySelectorAll("th")].map((c) => c.textContent)).toEqual(["Check", "Status"]);
    expect(container.querySelector("td strong")?.textContent).toBe("Simulation");
    expect(container.querySelectorAll("tbody tr")).toHaveLength(2);
  });

  it("a line with a pipe but no separator row stays a paragraph", () => {
    expect(parseMarkdown("a | b\nc").map((b) => b.type)).toEqual(["paragraph"]);
    expect(parseMarkdown("a | b\n---").map((b) => b.type)).not.toContain("table");
    // Short GFM separators (small models write them) still make a table.
    expect(parseMarkdown("|a|b|\n|-|:-|\n|1|2|")[0]).toMatchObject({ type: "table", head: ["a", "b"], align: [null, "left"], rows: [["1", "2"]] });
  });

  it("renders an unfinished code fence as code while streaming", () => {
    const blocks = parseMarkdown("Here:\n```\nassign a =");
    expect(blocks[1]).toMatchObject({ type: "code", open: true, text: "assign a =" });
  });

  it("renders inline styles and never turns model text into markup", () => {
    const { container } = render(<Markdown text={'Use `count` and **bold** and [docs](https://x.test). <img src=x onerror="alert(1)"> <script>bad()</script>'} />);
    expect(container.querySelector("code")?.textContent).toBe("count");
    expect(container.querySelector("strong")?.textContent).toBe("bold");
    // Links are inert text with the address in a tooltip: the webview must not navigate.
    expect(container.querySelector("a")).toBeNull();
    expect(container.querySelector(".md-link")?.getAttribute("title")).toBe("https://x.test");
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("script")).toBeNull();
    expect(container.textContent).toContain("<img");
  });
});

describe("/autopilot in the chat (ADR-020)", () => {
  let autopilotStart: ReturnType<typeof vi.fn>;
  beforeEach(() => {
    resetAssistantState();
    autopilotStart = vi.fn(() => Promise.resolve(1));
    setAssistantBridge({ autopilotStart } as unknown as AssistantBridge);
  });

  it("starts an Autopilot run with the text after the command and opens the Autopilot tab; the chat model gets nothing", async () => {
    await act(() => sendMessage("/autopilot  a SHA-256 core\nwith a testbench"));
    expect(autopilotStart).toHaveBeenCalledWith(ROOT, { prompt: "a SHA-256 core\nwith a testbench", approve_all: false });
    expect(bridge.send).not.toHaveBeenCalled();
    expect(tabsStore.get().activeId).toBe("autopilot");
    expect(agentStore.get().busy).toBe(false);
    expect(agentStore.get().items.at(-1)).toMatchObject({ kind: "notice", level: "info", text: /Autopilot started/ });
  });

  it("asks what to build when nothing follows, and never starts a second run", async () => {
    await act(() => sendMessage("/autopilot"));
    expect(agentStore.get().items.at(-1)).toMatchObject({ kind: "notice", level: "error", text: /Write what to build/ });
    runStore.set((s) => ({ ...s, phase: "running" }));
    await act(() => sendMessage("/autopilot a fifo"));
    expect(agentStore.get().items.at(-1)).toMatchObject({ kind: "notice", level: "error", text: /already going/ });
    expect(autopilotStart).not.toHaveBeenCalled();
  });

  it("a message that only mentions autopilot goes to the chat model", async () => {
    await act(() => sendMessage("what does /autopilotx do? and /autopilot later"));
    expect(bridge.send).toHaveBeenCalled();
    expect(autopilotStart).not.toHaveBeenCalled();
  });
});

describe("saved chats (ADR-019)", () => {
  it("the app's own reminder to simulate is not shown as something the person typed", () => {
    const items = itemsFromMessages([
      { role: "user", content: [{ type: "text", text: "fix the testbench" }] },
      { role: "assistant", content: [{ type: "text", text: "All checks pass." }] },
      { role: "user", content: [{ type: "text", text: "<indie_check>Before you finish: run simulate.</indie_check>" }] },
      { role: "assistant", content: [{ type: "text", text: "The simulation fails." }] },
    ]);
    expect(items.filter((i) => i.kind === "user").map((i) => (i as { text: string }).text)).toEqual(["fix the testbench"]);
  });

  it("the Rust shapes parse, and a saved chat shows what was typed, the answers and finished tool cards", () => {
    expect(parseChats(fixture("chats"))[0]).toMatchObject({ title: "Why does sim fail?", model: "qwen2.5-coder:3b", messages: 4 });
    expect(parseOpenedChat(fixture("chat_already_open"))).toEqual({ kind: "already_open", session: "chat-2" });
    const opened = parseOpenedChat(fixture("chat_opened"));
    if (opened.kind !== "opened") throw new Error("expected an opened chat");
    const items = itemsFromMessages(opened.chat.messages);
    expect(items.map((i) => i.kind)).toEqual(["user", "assistant", "tool", "tool", "assistant"]);
    // The project context sent with the question is not shown as the question.
    expect(items[0]).toMatchObject({ text: "Why does sim fail?" });
    expect(items[2]).toMatchObject({ name: "read_file", status: "ok", output: "module counter" });
    // A past edit proposal is history: a finished card, never an Apply button.
    expect(items[3]).toMatchObject({ name: "propose_edit", status: "error" });
    expect(items.some((i) => i.kind === "edit")).toBe(false);
  });

  it("typing the start of /autopilot shows it as a hint, and Tab completes it", () => {
    expect(slashSuggestion("/")?.name).toBe("/autopilot");
    expect(slashSuggestion("  /AUT")?.name).toBe("/autopilot");
    for (const done of ["/autopilot", "/autopilot a uart", "/x", "hello", ""]) expect(slashSuggestion(done)).toBeNull();

    render(<AgentPanel />);
    const box = screen.getByLabelText("Message to the assistant") as HTMLTextAreaElement;
    act(() => draftStore.set("/aut"));
    expect(screen.getByRole("status").textContent).toMatch(/\/autopilot build a whole design · Tab to complete/);
    expect(box.getAttribute("aria-describedby")).toBe("agent-slash-hint");
    fireEvent.keyDown(box, { key: "Tab" });
    expect(draftStore.get()).toBe("/autopilot ");
    expect(screen.queryByText(/Tab to complete/)).toBeNull();
    // Without a hint, Tab is left alone (it moves focus).
    expect(fireEvent.keyDown(box, { key: "Tab" })).toBe(true);
    expect(draftStore.get()).toBe("/autopilot ");
  });

  it("History lists the saved chats; opening one continues it in the empty tab", async () => {
    render(<AgentPanel />);
    fireEvent.click(screen.getByRole("button", { name: "Chat history" }));
    const row = await screen.findByRole("button", { name: /^Why does sim fail\?/ });
    await act(async () => fireEvent.click(row));
    expect(bridge.openChat).toHaveBeenCalledWith(ROOT, "main", "chat-1765000000000-ab12");
    expect(screen.queryByTestId("chat-history")).toBeNull();
    expect(screen.getByText("The counter steps by 2.")).toBeTruthy();
    expect(chatTabsStore.get().tabs).toHaveLength(1);
  });

  it("a chat is opened in a new tab when this one has messages, and an open chat is not opened twice", async () => {
    agentStore.set((s) => ({ ...s, items: [{ kind: "user", id: "u0", text: "busy here" }] }));
    render(<AgentPanel />);
    fireEvent.click(screen.getByRole("button", { name: "Chat history" }));
    await act(async () => fireEvent.click(await screen.findByRole("button", { name: /^Why does sim fail\?/ })));
    expect(bridge.openChat).toHaveBeenCalledWith(ROOT, "chat-2", "chat-1765000000000-ab12");
    expect(chatTabsStore.get()).toMatchObject({ active: "chat-2" });
    expect(chatTabsStore.get().tabs).toHaveLength(2);

    act(() => switchTab("main"));
    vi.mocked(bridge.openChat).mockResolvedValueOnce({ kind: "already_open", session: "chat-2" });
    fireEvent.click(screen.getByRole("button", { name: "Chat history" }));
    await act(async () => fireEvent.click(await screen.findByRole("button", { name: /^Why does sim fail\?/ })));
    expect(chatTabsStore.get()).toMatchObject({ active: "chat-2" });
    expect(chatTabsStore.get().tabs).toHaveLength(2);
  });

  it("deleting a chat asks first, then removes it", async () => {
    render(<AgentPanel />);
    fireEvent.click(screen.getByRole("button", { name: "Chat history" }));
    fireEvent.click(await screen.findByRole("button", { name: /Delete chat: Why does sim fail/ }));
    expect(bridge.deleteChat).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("button", { name: /^Why does sim fail\?/ })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Delete chat: Why does sim fail/ }));
    expect(screen.getByText("Delete this chat?")).toBeTruthy();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Delete" })));
    expect(bridge.deleteChat).toHaveBeenCalledWith(ROOT, "chat-1765000000000-ab12");
    expect(screen.getByText(/No saved chats yet/)).toBeTruthy();
  });
});

describe("the request preview", () => {
  it("a preview without headers (an older local model build) still parses; a preview error is shown as itself", () => {
    const local = { request: { method: "POST", url: "http://127.0.0.1:11434/api/chat", body: {} }, context: null, history_messages: 0 };
    expect(parsePreview(local).request.headers).toEqual({});
    expect(() => parsePreview({ request: { error: "Endpoint not allowed" }, context: null, history_messages: 0 })).toThrow("Endpoint not allowed");
  });
});

describe("the panel", () => {
  it("offers every kind of model when none is connected, and re-checks on demand", async () => {
    agentStore.set((s) => ({ ...s, status: MISSING }));
    const status = vi.fn().mockResolvedValueOnce(MISSING).mockResolvedValueOnce(CONFIGURED);
    setAgentBridge(fakeBridge({ status }));
    render(<AgentPanel />);
    const empty = await screen.findByTestId("agent-no-key");
    expect(empty.textContent).toContain("indie auth login");
    for (const kind of ["On this computer", "Another provider", "Anthropic Claude"]) expect(empty.textContent).toContain(kind);
    expect(screen.queryByLabelText("Message to the assistant")).toBeNull();
    // Still missing after the first check; the second finds the key.
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    await waitFor(() => expect(status).toHaveBeenCalledTimes(2));
    await screen.findByLabelText("Message to the assistant");
  });

  it("renders a streamed answer with collapsible tool cards", async () => {
    render(<AgentPanel />);
    await act(async () => {
      draftStore.set("why does sim fail?");
      await sendDraft();
    });
    expect(bridge.send).toHaveBeenCalledWith(ROOT, "why does sim fail?", "main");
    expect(screen.getByText("why does sim fail?")).toBeTruthy();

    emit(1, { type: "text_delta", text: "I will **read** the file." });
    emit(1, { type: "tool_call_started", id: "t1", name: "read_file", input: { path: "rtl/counter.v" } }, 5000);
    // Running: shown with its input hint, collapsed.
    const head = screen.getByRole("button", { name: /read_file/ });
    expect(head.getAttribute("aria-expanded")).toBe("false");
    expect(head.textContent).toContain("rtl/counter.v");
    expect(head.textContent).toContain("running");
    emit(1, { type: "tool_call_result", id: "t1", name: "read_file", output: "module counter;", is_error: false }, 5420);
    expect(head.textContent).toContain("420 ms");
    fireEvent.click(head);
    expect(head.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByText("module counter;")).toBeTruthy();
    expect(screen.getByText(/"path": "rtl\/counter.v"/)).toBeTruthy();

    emit(1, { type: "text_delta", text: "The step is wrong." });
    emit(1, { type: "turn_complete" });
    expect(screen.getByText("read").tagName).toBe("STRONG");
    expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
  });

  it("shows an error state on a tool card and keeps the error text", () => {
    render(<AgentPanel />);
    emit(1, { type: "tool_call_started", id: "t1", name: "lint", input: {} });
    emit(1, { type: "tool_call_result", id: "t1", name: "lint", output: "verilator not found", is_error: true });
    const head = screen.getByRole("button", { name: /lint/ });
    expect(head.textContent).toContain("error");
    fireEvent.click(head);
    expect(screen.getByText("Error")).toBeTruthy();
    expect(screen.getByText("verilator not found")).toBeTruthy();
  });

  it("has a Stop button while a turn runs and it cancels", async () => {
    render(<AgentPanel />);
    emit(1, { type: "text_delta", text: "thinking" });
    const stop = screen.getByRole("button", { name: /Stop/ });
    fireEvent.click(stop);
    await waitFor(() => expect(bridge.cancel).toHaveBeenCalled());
    emit(1, { type: "cancelled" });
    expect(screen.queryByRole("button", { name: /Stop/ })).toBeNull();
    expect(screen.getByText("Stopped.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Send" })).toBeTruthy();
  });

  it("sends with Enter, keeps Shift+Enter for a new line, and never sends a blank message", async () => {
    render(<AgentPanel />);
    const box = screen.getByLabelText("Message to the assistant");
    fireEvent.change(box, { target: { value: "hello" } });
    fireEvent.keyDown(box, { key: "Enter", shiftKey: true });
    expect(bridge.send).not.toHaveBeenCalled();
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(bridge.send).toHaveBeenCalledWith(ROOT, "hello", "main"));
    expect(draftStore.get()).toBe("");
    await sendMessage("   ");
    expect(bridge.send).toHaveBeenCalledTimes(1);
  });

  it("reports a failed start (for example a busy backend) and frees the box", async () => {
    setAgentBridge(fakeBridge({ send: vi.fn(() => Promise.reject(new Error("the assistant is still answering"))) }));
    await sendMessage("hi");
    const s = agentStore.get();
    expect(s.busy).toBe(false);
    expect(s.items.at(-1)).toMatchObject({ kind: "notice", level: "error", text: "the assistant is still answering" });
  });

  it("needs an open project to send", async () => {
    projectStore.set({ info: null, tree: [], loading: false, error: null });
    await sendMessage("hi");
    expect(bridge.send).not.toHaveBeenCalled();
    expect(agentStore.get().items.at(-1)).toMatchObject({ level: "error" });
  });

  it("New chat resets the backend and ignores the old turn's late events", async () => {
    render(<AgentPanel />);
    emit(2, { type: "text_delta", text: "old" });
    await act(async () => {
      await resetChat();
    });
    expect(bridge.reset).toHaveBeenCalled();
    expect(agentStore.get().items).toEqual([]);
    expect(agentStore.get().busy).toBe(false);
    emit(4, { type: "text_delta", text: "late" });
    expect(agentStore.get().items).toEqual([]);
    emit(5, { type: "text_delta", text: "new" });
    expect(agentStore.get().items).toHaveLength(1);
  });
});

describe("chat tabs", () => {
  it("tabs come first, then the assistant header; the model picker sits by Send and lists this computer and saved online models", async () => {
    const st = (n: string) => parseModelStatus(modelFixtures[`../assistant/fixtures/status_${n}.json`]);
    rememberEndpoint({ endpoint: "https://integrate.api.nvidia.com/v1", model: "new/model", allow_remote: true });
    act(() => modelStore.set((s) => ({ ...s, status: { ...st("endpoint_not_allowed"), allow_remote: true, ollama: st("ready").local } })));
    try {
      const { container } = render(<AgentPanel />);
      const tabs = screen.getByRole("button", { name: "Chat 1" });
      const title = screen.getByRole("heading", { name: /AI assistant/ });
      expect(tabs.compareDocumentPosition(title) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
      const picker = screen.getByLabelText("Model for this chat") as HTMLSelectElement;
      expect(container.querySelector(".agent-composer__bar")?.contains(picker)).toBe(true);
      const labels = Array.from(picker.options).map((o) => o.textContent);
      expect(labels).toContain("qwen2.5-coder:7b (local)");
      expect(labels).toContain("new/model (integrate.api.nvidia.com)");
      const nv = Array.from(picker.options).find((o) => o.textContent === "new/model (integrate.api.nvidia.com)")!;
      fireEvent.change(picker, { target: { value: nv.value } });
      await waitFor(() => expect(bridge.setModel).toHaveBeenCalledWith("main", { provider: "local", model: "new/model", endpoint: "https://integrate.api.nvidia.com/v1", allow_remote: true }));
    } finally {
      forgetEndpoint("https://integrate.api.nvidia.com/v1", "new/model");
      act(() => modelStore.set((s) => ({ ...s, status: null })));
    }
  });

  it("the model status follows the chat's own model, and says local", async () => {
    const statusFn = vi.fn(() => Promise.resolve({ configured: true, source: null, model: "m" } as never));
    void statusFn;
    render(<AgentPanel />);
    fireEvent.click(screen.getByRole("button", { name: "New chat tab" }));
    const picker = screen.getByLabelText("Model for this chat") as HTMLSelectElement;
    expect(Array.from(picker.options).some((o) => /this computer/.test(o.textContent ?? ""))).toBe(false);
  });

  it("Anthropic Claude is in the chat's model list only once its key is saved", () => {
    const st = (n: string) => parseModelStatus(modelFixtures[`../assistant/fixtures/status_${n}.json`]);
    act(() => modelStore.set((s) => ({ ...s, status: { ...st("ready"), claude_configured: false } })));
    try {
      render(<AgentPanel />);
      const labels = () => Array.from((screen.getByLabelText("Model for this chat") as HTMLSelectElement).options).map((o) => o.textContent);
      expect(labels()).not.toContain("Anthropic Claude");
      act(() => modelStore.set((s) => ({ ...s, status: { ...st("ready"), claude_configured: true } })));
      expect(labels()).toContain("Anthropic Claude");
    } finally {
      act(() => modelStore.set((s) => ({ ...s, status: null })));
    }
  });

  it("each tab is its own conversation with its own model; background events wait in their tab", async () => {
    const st = (n: string) => parseModelStatus(modelFixtures[`../assistant/fixtures/status_${n}.json`]);
    act(() => modelStore.set((s) => ({ ...s, status: st("ready") })));
    render(<AgentPanel />);
    emit(1, { type: "text_delta", text: "first tab" });
    fireEvent.click(screen.getByRole("button", { name: "New chat tab" }));
    expect(agentStore.get().items).toEqual([]);
    fireEvent.change(screen.getByLabelText("Model for this chat"), { target: { value: "claude" } });
    await waitFor(() => expect(bridge.setModel).toHaveBeenCalledWith("chat-2", { provider: "claude" }));

    // The first tab keeps answering in the background.
    act(() => handleAgentPayload({ ...at(1, { type: "text_delta", text: " more" }), session: "main" }));
    expect(agentStore.get().items).toEqual([]);

    fireEvent.click(screen.getByRole("button", { name: "Chat 1" }));
    const text = JSON.stringify(agentStore.get().items);
    expect(text).toContain("first tab more");
    fireEvent.click(screen.getByRole("button", { name: "Close chat 2" }));
    await waitFor(() => expect(bridge.close).toHaveBeenCalledWith("chat-2"));
    expect(screen.queryByRole("button", { name: "Chat 2" })).toBeNull();
  });
});

describe("edit approval", () => {
  async function withProposal() {
    render(<AgentPanel />);
    emit(1, proposal());
    emit(1, { type: "turn_complete" });
    return screen.getByRole("group", { name: "Proposed edit to rtl/counter.v" });
  }

  it("shows the proposal as a diff of what is on disk against the new text", async () => {
    const card = await withProposal();
    expect(within(card).getByText("The counter must step by one.")).toBeTruthy();
    expect((await within(card).findByTestId("diff-original")).textContent).toBe("count + 2'd2");
    expect(within(card).getByTestId("diff-modified").textContent).toBe("count + 1'b1");
    expect(within(card).getByTestId("diff-stub").getAttribute("data-side-by-side")).toBe("true");
    // The inline view is one click away.
    fireEvent.click(within(card).getByRole("button", { name: "Inline view" }));
    expect(within(card).getByTestId("diff-stub").getAttribute("data-side-by-side")).toBe("false");
    // Nothing is applied just by showing it.
    expect(bridge.applyEdit).not.toHaveBeenCalled();
  });

  it("Apply writes through the backend by id, notifies the editor and refreshes the tree", async () => {
    const card = await withProposal();
    const applied: string[] = [];
    const off = onEditApplied((a) => applied.push(`${a.path}=${a.new_content}`));
    fireEvent.click(within(card).getByRole("button", { name: "Apply" }));
    await within(card).findByText("Applied to disk");
    expect(bridge.applyEdit).toHaveBeenCalledWith("edit-1", "main");
    expect(applied).toEqual(["rtl/counter.v=applied edit-1"]);
    expect(within(card).queryByRole("button", { name: "Apply" })).toBeNull();
    off();
  });

  it("Reject tells the backend and closes the card", async () => {
    const card = await withProposal();
    fireEvent.click(within(card).getByRole("button", { name: "Reject" }));
    await within(card).findByText(/You rejected this proposal/);
    expect(bridge.rejectEdit).toHaveBeenCalledWith("edit-1", "main");
    expect(bridge.applyEdit).not.toHaveBeenCalled();
  });

  it("refuses a stale proposal with the core's message and leaves only Dismiss", async () => {
    const stale = "rtl/counter.v changed since the edit was proposed; ask for a new proposal";
    setAgentBridge(fakeBridge({ applyEdit: vi.fn(() => Promise.reject(new Error(stale))) }));
    const card = await withProposal();
    const applied = vi.fn();
    const off = onEditApplied(applied);
    fireEvent.click(within(card).getByRole("button", { name: "Apply" }));
    const alert = await within(card).findByRole("alert");
    expect(alert.textContent).toBe(stale);
    expect(applied).not.toHaveBeenCalled();
    expect((within(card).getByRole("button", { name: "Apply" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(within(card).getByRole("button", { name: "Dismiss" }));
    await within(card).findByText(/You rejected this proposal/);
    off();
  });

  it("does not overwrite unsaved editor changes and never asks the backend", async () => {
    const card = await withProposal();
    tabsStore.set({ tabs: [], activeId: null, dirty: { "file:c:/proj/rtl/counter.v": true } });
    fireEvent.click(within(card).getByRole("button", { name: "Apply" }));
    const alert = await within(card).findByRole("alert");
    expect(alert.textContent).toContain("unsaved changes");
    expect(bridge.applyEdit).not.toHaveBeenCalled();
    // Still pending: after saving, Apply works.
    tabsStore.set({ tabs: [], activeId: null, dirty: {} });
    await act(async () => {
      await applyEdit("edit-1");
    });
    expect(bridge.applyEdit).toHaveBeenCalledWith("edit-1", "main");
  });

  it("a newer proposal for the same file replaces the older card's buttons", async () => {
    const card = await withProposal();
    emit(2, { type: "edit_superseded", edit_id: "edit-1" });
    expect(within(card).queryByRole("button", { name: "Apply" })).toBeNull();
    await act(async () => {
      await rejectEdit("edit-1");
      await applyEdit("edit-1");
    });
    expect(bridge.applyEdit).not.toHaveBeenCalled();
  });

  it("opens the same proposal in an editor tab for a roomier review", async () => {
    const card = await withProposal();
    fireEvent.click(within(card).getByRole("button", { name: "Open in a tab" }));
    const tab = tabsStore.get().tabs.find((t) => t.kind === "agent-diff");
    expect(tab?.params).toEqual({ editId: "edit-1" });
  });
});

describe("Explain this", () => {
  const problem = () => {
    runsStore.set((s) => ({ ...s, latest: { sim: simRecord() }, last: { op: "sim", record: simRecord() } }));
    return collectProblems(runsStore.get().latest)[0]!;
  };

  it("builds a question that quotes the diagnostic and names the run", () => {
    const rec = simRecord();
    const text = explainProblemMessage(problem(), rec, ROOT);
    expect(text).toContain("rtl/counter.v:15:9");
    expect(text).toContain("count mismatch at t=40");
    expect(text).toContain("run id 20261126-183848");
    expect(runIdOf(rec)).toBe("20261126-183848");
    expect(explainRunMessage(rec)).toContain("Run id 20261126-183848 (sim): FAIL: tb_counter");
    expect(explainRunMessage(rec)).toMatch(/^Why did the sim run fail\?/);
  });

  it("a Problems entry is sent as a prefilled question and opens the panel", async () => {
    const p = problem();
    await act(async () => {
      await explainProblem(p);
    });
    expect(layoutStore.get().rightActivity).toBe("agent");
    expect(bridge.send).toHaveBeenCalledTimes(1);
    const [root, sent] = vi.mocked(bridge.send).mock.calls[0]!;
    expect(root).toBe(ROOT);
    expect(sent).toContain("count mismatch at t=40");
    expect(sent).toContain("20261126-183848");
  });

  it("a failed run is sent with its id", async () => {
    await act(async () => {
      await explainRun(simRecord());
    });
    expect(vi.mocked(bridge.send).mock.calls[0]![1]).toContain("Run id 20261126-183848");
  });

  it("without a key the question waits in the message box", async () => {
    agentStore.set((s) => ({ ...s, status: MISSING }));
    await act(async () => {
      await explainRun(simRecord());
    });
    expect(bridge.send).not.toHaveBeenCalled();
    expect(draftStore.get()).toContain("Run id 20261126-183848");
  });

  it("the panel lists problems with Explain buttons and a failed run button", async () => {
    problem();
    render(<AgentPanel />);
    const strip = screen.getByText("Explain this").closest("details")!;
    expect(within(strip).getByText(/count mismatch/)).toBeTruthy();
    fireEvent.click(within(strip).getByRole("button", { name: "Explain" }));
    await waitFor(() => expect(bridge.send).toHaveBeenCalledTimes(1));
    emit(1, { type: "turn_complete" });
    fireEvent.click(within(strip).getByRole("button", { name: "Explain run" }));
    await waitFor(() => expect(bridge.send).toHaveBeenCalledTimes(2));
  });

  it("a cancelled run is not offered for explanation", () => {
    const cancelled = simRecord({ commands: [{ tool: "vvp", argv: ["vvp"], exit_code: null, duration_ms: 1, cancelled: true } as never] });
    runsStore.set((s) => ({ ...s, last: { op: "sim", record: cancelled } }));
    render(<AgentPanel />);
    expect(screen.queryByRole("button", { name: "Explain run" })).toBeNull();
  });
});

describe("What will be sent?", () => {
  it("shows the exact next request from the backend, with the key redacted", async () => {
    render(<AgentPanel />);
    expect(screen.queryByTestId("privacy-preview")).toBeNull();
    fireEvent.change(screen.getByLabelText("Message to the assistant"), { target: { value: "why does sim fail?" } });
    fireEvent.click(screen.getByLabelText("What will be sent?"));
    const box = await screen.findByTestId("privacy-preview");
    expect(box.textContent).toContain("api.anthropic.com");
    expect(box.textContent).toContain("x-api-key: <redacted>");
    expect(box.textContent).toContain("3 tools");
    expect(box.textContent).toContain("latest sim failed");
    await waitFor(() => expect(bridge.preview).toHaveBeenCalledWith(ROOT, "why does sim fail?", "main"));
    // Looking at it sends nothing.
    expect(bridge.send).not.toHaveBeenCalled();
    fireEvent.click(screen.getByLabelText("What will be sent?"));
    expect(screen.queryByTestId("privacy-preview")).toBeNull();
  });
});

describe("askAgent", () => {
  it("opens the secondary side bar", async () => {
    layoutStore.set((s) => ({ ...s, rightActivity: null }));
    await act(async () => {
      await askAgent("hello");
    });
    expect(layoutStore.get().rightActivity).toBe("agent");
  });
});
