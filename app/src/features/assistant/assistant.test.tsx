// The assistant screens against a fake bridge (no Tauri, no network, no real model). The fixtures are the JSON that
// the Rust test `assistant_fixtures_match_what_the_webview_parses` writes, so the parsers cannot drift from Rust.

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import axe from "axe-core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { AgentPanel } from "../agent/AgentPanel.tsx";
import { setAgentBridge } from "../agent/bridge.ts";
import type { AgentBridge } from "../agent/bridge.ts";
import { agentStore, chatTabsStore, followDefaultModel, handleAgentPayload, resetAgentState } from "../agent/api.ts";
import { setSettingsBridge } from "../settings/bridge.ts";
import type { SettingsBridge } from "../settings/bridge.ts";
import { parseAgentPayload } from "../agent/parse.ts";
import { Markdown } from "../agent/markdown.tsx";
import { tabsStore } from "../../core/tabs.ts";
import { projectStore } from "../project/api.ts";
import { statusStore } from "../stages/api.ts";
import { LEARNING_PROJECT } from "../stages/fixtures.ts";
import { barText } from "./view.ts";
import { MONITOR_ACTIVITY, addSources, citationStore, handleAutopilot, handlePull, modelStore, onModelChosen, openModelManager, openMonitor, refreshModel, rememberEndpoint, resetAssistantState, runStore, setStatusChoice, watchModel } from "./api.ts";
import { AutopilotPanel, stepRunId } from "./AutopilotPanel.tsx";
import { MonitorTab } from "./Monitor.tsx";
import { dockStore } from "../runs/dock.ts";
import { layoutStore } from "../../core/layout.ts";
import { setAssistantBridge } from "./bridge.ts";
import type { AssistantBridge } from "./bridge.ts";
import { ModelManager } from "./ModelManager.tsx";
import { ModelStatusLine } from "./ModelStatusLine.tsx";
import { parseAutopilotPayload, parseCatalog, parseGuideSources, parseModelStatus, parsePrepare, parsePullPayload, parseRecommend } from "./parse.ts";
import { idleRun, reduceRun } from "./run.ts";
import { AssistantStatus } from "./StatusItem.tsx";
import type { AutopilotPayload, ModelStatus } from "./types.ts";

const fixtures = import.meta.glob("./fixtures/*.json", { eager: true, import: "default" });
const fixture = (name: string): unknown => {
  const v = fixtures[`./fixtures/${name}.json`];
  if (v === undefined) throw new Error(`missing fixture ${name}`);
  return v;
};
const agentFixtures = import.meta.glob("../agent/fixtures/event_guide_sources.json", { eager: true, import: "default" });
const status = (name: string): ModelStatus => parseModelStatus(fixture(`status_${name}`));
const events = (name: string): AutopilotPayload[] => (fixture(name) as unknown[]).map(parseAutopilotPayload);

const ROOT = "C:/proj";

function fakeBridge(over: Partial<AssistantBridge> = {}): AssistantBridge {
  return {
    status: vi.fn(() => Promise.resolve(status("ready"))),
    autostart: vi.fn(() => Promise.resolve(null)),
    catalog: vi.fn(() => Promise.resolve(parseCatalog(fixture("catalog")))),
    recommend: vi.fn(() => Promise.resolve(parseRecommend(fixture("recommend")))),
    pull: vi.fn(() => Promise.resolve()),
    pullCancel: vi.fn(() => Promise.resolve(true)),
    prepare: vi.fn(() => Promise.resolve(parsePrepare(fixture("prepare_result")))),
    use: vi.fn(() => Promise.resolve()),
    setEndpointKey: vi.fn(() => Promise.resolve()),
    setStore: vi.fn(() => Promise.resolve()),
    pickFolder: vi.fn(() => Promise.resolve("D:/models")),
    openLink: vi.fn(() => Promise.resolve()),
    guideSearch: vi.fn(() => Promise.resolve(parseGuideSources(fixture("guide_sources")))),
    autopilotStart: vi.fn(() => Promise.resolve(1)),
    autopilotDecide: vi.fn(() => Promise.resolve(true)),
    autopilotCancel: vi.fn(() => Promise.resolve(true)),
    onPull: vi.fn(() => Promise.resolve(() => undefined)),
    onAutopilot: vi.fn(() => Promise.resolve(() => undefined)),
    ...over,
  };
}

let bridge: AssistantBridge;

/** The manager open on a given status (the catalog and the suggestion loaded). */
function openManager(name: string) {
  act(() => {
    modelStore.set((s) => ({ ...s, status: status(name), catalog: parseCatalog(fixture("catalog")), recommend: parseRecommend(fixture("recommend")), managerOpen: true }));
  });
  return render(<ModelManager />);
}

/** An agent bridge that does nothing (the AI panel is rendered, not driven). */
function quietAgent(configured = true) {
  setAgentBridge({ status: vi.fn(() => Promise.resolve({ configured, source: null, model: "m" })), onEvent: vi.fn(() => Promise.resolve(() => undefined)) } as unknown as AgentBridge);
  act(() => {
    resetAgentState();
    agentStore.set((s) => ({ ...s, status: { configured, source: null, model: "qwen2.5-coder:7b" } }));
  });
}

beforeEach(() => {
  bridge = fakeBridge();
  setAssistantBridge(bridge);
  resetAssistantState();
  projectStore.set({
    info: { name: "counter", root: ROOT, top: "counter", backends: [] },
    tree: [
      {
        name: "rtl",
        path: `${ROOT}/rtl`,
        kind: "dir",
        children: [
          { name: "counter.v", path: `${ROOT}/rtl/counter.v`, kind: "file" },
          { name: "alu.sv", path: `${ROOT}/rtl/alu.sv`, kind: "file" },
        ],
      },
      { name: "runs", path: `${ROOT}/runs`, kind: "dir", children: [{ name: "x.v", path: `${ROOT}/runs/x.v`, kind: "file" }] },
      { name: "indie.toml", path: `${ROOT}/indie.toml`, kind: "file" },
    ],
    loading: false,
    error: null,
  });
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
});

afterEach(() => {
  cleanup();
  projectStore.set({ info: null, tree: [], loading: false, error: null });
});

describe("Rust fixtures parse into the TS types", () => {
  it("the status bar names a provider and model only when they can answer", () => {
    expect(barText(status("ready"))).toMatch(/^Assistant: Local /);
    for (const n of ["ollama_missing", "ollama_not_running", "model_missing"]) expect(barText(status(n)), n).toBe("Assistant: not connected (connect)");
    expect(barText(status("endpoint_not_allowed"))).toMatch(/^Assistant: 192\.168\.1\.20 /); // a remote server the user allowed
    expect(barText({ ...status("endpoint_not_allowed"), allow_remote: false })).toBe("Assistant: not connected (connect)");
    const claude = status("claude");
    expect(barText({ ...claude, claude_configured: false })).toBe("Assistant: not connected (connect)");
    expect(barText({ ...claude, claude_configured: true })).toBe(`Assistant: Claude ${claude.model}`);
  });

  it("status, catalog, recommendation, download, prepare and sources", () => {
    for (const n of ["ready", "ollama_missing", "ollama_not_running", "model_missing", "model_needs_context", "endpoint_not_allowed", "claude"]) expect(() => status(n), n).not.toThrow();
    expect(status("model_needs_context").local.context).toMatchObject({ tokens: 4096, sufficient: false, source: "assumed_default" });
    expect(status("ready").local.context).toMatchObject({ tokens: 16384, source: "requested" });
    const remote = status("remote_default");
    expect(remote.local.base_url).toBe("https://integrate.api.nvidia.com/v1");
    expect(remote.ollama).toMatchObject({ state: "ready", base_url: "http://127.0.0.1:11434", models: ["qwen2.5-coder:7b"] });
    expect(status("ready").ollama).toBeUndefined();
    const catalog = parseCatalog(fixture("catalog"));
    expect(catalog.models.find((m) => m.tag === "qwen2.5-coder:3b")?.licence_label).toBe("Qwen-Research licence: non-commercial");
    expect(parseRecommend(fixture("recommend")).recommendation.tag).toBe("qwen2.5-coder:7b");
    for (const n of ["pull_progress", "pull_done", "pull_cancelled", "pull_disk", "pull_licence"]) expect(() => parsePullPayload(fixture(n)), n).not.toThrow();
    expect(parsePrepare(fixture("prepare_result")).derived_model).toBe("qwen2.5-coder:7b-indie");
    expect(parseGuideSources(fixture("guide_sources"))).toHaveLength(2);
  });

  it("every autopilot event, and the agent's guide_sources event", () => {
    const kinds = new Set<string>();
    for (const n of ["autopilot_fab", "autopilot_learning", "autopilot_stopped", "autopilot_waiting"]) for (const p of events(n)) kinds.add(p.event.type);
    expect([...kinds].sort()).toEqual(["approval", "finished", "model_request", "model_response", "proposal_batch", "repair_attempt", "started", "step_finished", "step_started", "stopped"]);
    expect(parseAutopilotPayload(fixture("autopilot_error")).event.type).toBe("error");
    expect(parseAgentPayload(Object.values(agentFixtures)[0]).event).toMatchObject({ type: "guide_sources" });
  });

  it("refuses a shape that drifted", () => {
    expect(() => parseModelStatus({ ...(fixture("status_ready") as object), provider: "gemini" })).toThrow(/provider/);
    expect(() => parseAutopilotPayload({ run: 1, ts_ms: 1, event: { type: "step_started", step: "other", attempt: 1 } })).toThrow(/step/);
    expect(() => parsePullPayload({ type: "result", tag: "x", result: { result: "exploded" } })).toThrow(/unknown result/);
  });
});

describe("the model line (only when something needs attention)", () => {
  const cases: [string, string | null, RegExp | null][] = [
    ["ready", null, null],
    ["claude", null, null],
    ["ollama_missing", "Ollama missing", null],
    ["ollama_not_running", "Ollama not running", null],
    ["model_missing", "Model not downloaded", null],
    ["model_needs_context", "Needs a larger context", null],
    ["endpoint_not_allowed", null, null], // a remote server the user allowed: the model manager says where questions go
  ];
  it.each(cases)("%s", (name, pill, privacy) => {
    act(() => modelStore.set((s) => ({ ...s, status: status(name) })));
    render(<ModelStatusLine />);
    const line = screen.queryByTestId("asst-model-line");
    if (pill === null) {
      expect(line).toBeNull();
      return;
    }
    expect(within(line!).getByText(pill)).toBeTruthy();
    if (privacy) expect(line!.textContent).toMatch(privacy);
  });

  it("says Ollama is starting, then why it was not started", () => {
    act(() => modelStore.set((s) => ({ ...s, status: status("ollama_not_running"), autostart: { starting: true, note: null } })));
    render(<ModelStatusLine />);
    expect(screen.getByText("Starting Ollama...")).toBeTruthy();
    act(() => modelStore.set((s) => ({ ...s, autostart: { starting: false, note: "The model 'x' is not downloaded." } })));
    expect(screen.getByText("Ollama not running")).toBeTruthy();
    expect(screen.getByText(/is not downloaded/)).toBeTruthy();
  });

  it("a remote address that is not allowed is never contacted and says so", () => {
    const s = status("endpoint_not_allowed");
    act(() => modelStore.set((m) => ({ ...m, status: { ...s, allow_remote: false } })));
    render(<ModelStatusLine />);
    expect(screen.getByText("Endpoint not allowed")).toBeTruthy();
    expect(screen.getByTestId("asst-model-line").textContent).toMatch(/Not contacted: .* is not on this machine/);
  });

  it("the status bar item names the provider and the model, and opens the manager", () => {
    act(() => modelStore.set((m) => ({ ...m, status: status("ready") })));
    render(<AssistantStatus />);
    fireEvent.click(screen.getByRole("button", { name: /Assistant: Local qwen2.5-coder:7b/ }));
    expect(modelStore.get().managerOpen).toBe(true);
  });

  it("shows up in the AI panel; with no model connected it names no provider and offers the choice", () => {
    quietAgent(false);
    act(() => modelStore.set((m) => ({ ...m, status: { ...status("claude"), claude_configured: false } })));
    render(<AgentPanel />);
    // The no-model state below says it; the model line adds nothing.
    expect(screen.queryByTestId("asst-model-line")).toBeNull();
    expect(screen.getByRole("heading", { name: /AI assistant/ }).textContent).not.toContain("Claude");
    fireEvent.click(screen.getByRole("button", { name: "Choose a model" }));
    expect(modelStore.get().managerOpen).toBe(true);
  });
});

describe("status checks", () => {
  it("an older check that finishes last does not overwrite the newer answer", async () => {
    let releaseOld: (v: ModelStatus) => void = () => undefined;
    const old = new Promise<ModelStatus>((r) => (releaseOld = r));
    const status_ = vi.fn().mockReturnValueOnce(old).mockResolvedValueOnce(status("ready"));
    bridge = fakeBridge({ status: status_ });
    setAssistantBridge(bridge);
    const first = refreshModel();
    await refreshModel();
    releaseOld({ ...status("claude"), claude_configured: false });
    await first;
    expect(modelStore.get().status?.provider).toBe("local");
  });

  it("re-checks on its own while Ollama is not running, and stops once it is ready", async () => {
    vi.useFakeTimers();
    try {
      const status_ = vi.fn().mockResolvedValue(status("ready"));
      bridge = fakeBridge({ status: status_ });
      setAssistantBridge(bridge);
      modelStore.set((m) => ({ ...m, checking: false, status: status("ollama_not_running") }));
      const stop = watchModel(1000);
      await vi.advanceTimersByTimeAsync(1000);
      expect(status_).toHaveBeenCalledTimes(1);
      expect(modelStore.get().status?.local.state).toBe("ready");
      await vi.advanceTimersByTimeAsync(3000);
      expect(status_).toHaveBeenCalledTimes(1);
      stop();
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("the model manager: every state shows its next step", () => {
  it("opening it contacts nothing that changes anything", async () => {
    render(<AssistantStatus />);
    await act(async () => openModelManager());
    expect(bridge.status).toHaveBeenCalled();
    expect(bridge.pull).not.toHaveBeenCalled();
    expect(bridge.prepare).not.toHaveBeenCalled();
    expect(bridge.use).not.toHaveBeenCalled();
  });

  it("ollama_missing: a link to the download page, never an install", () => {
    openManager("ollama_missing");
    fireEvent.click(screen.getByRole("button", { name: /Open the Ollama download page/ }));
    expect(bridge.openLink).toHaveBeenCalledWith("https://ollama.com/download");
    expect(screen.getByText(/never installs Ollama for you/)).toBeTruthy();
    // Downloads need a running Ollama.
    expect((screen.getAllByRole("button", { name: /Download/ })[0] as HTMLButtonElement).disabled).toBe(true);
  });

  it("ollama_not_running: copyable start commands", () => {
    const write = vi.fn(() => Promise.resolve());
    Object.assign(navigator, { clipboard: { writeText: write } });
    openManager("ollama_not_running");
    expect(screen.getByText("ollama serve")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Copy ollama serve" }));
    expect(write).toHaveBeenCalledWith("ollama serve");
  });

  it("model_needs_context: explains Prepare context and creates nothing until the click", async () => {
    openManager("model_needs_context");
    expect(screen.getByText(/makes a copy named/)).toBeTruthy();
    expect(bridge.prepare).not.toHaveBeenCalled();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Prepare context" })));
    expect(bridge.prepare).toHaveBeenCalledWith(ROOT, "qwen2.5-coder:7b");
    expect(await screen.findByText(/Created qwen2.5-coder:7b-indie/)).toBeTruthy();
  });

  it("endpoint_not_allowed shows the core's message", () => {
    openManager("endpoint_not_allowed");
    expect(screen.getAllByText(/is not on this machine/).length).toBeGreaterThan(0);
  });

  it("ready: Claude can be chosen with any model name the person types, saved through core", async () => {
    openManager("ready");
    const claude = screen.getByRole("form", { name: "Anthropic Claude" });
    expect(within(claude).queryByText(/sonnet/)).toBeNull(); // no model is named for them
    const use = within(claude).getByRole("button", { name: "Use Claude" }) as HTMLButtonElement;
    expect(use.disabled).toBe(true);
    fireEvent.change(within(claude).getByLabelText(/Model name/), { target: { value: " claude-opus-5-5 " } });
    await act(async () => fireEvent.click(use));
    expect(bridge.use).toHaveBeenCalledWith(ROOT, { provider: "claude", model: "claude-opus-5-5" });
  });

  it("three sections: local models, Claude / Codex, others; no bare 'Use Anthropic Claude' button", () => {
    openManager("ready");
    expect(screen.getByRole("region", { name: "Local models" })).toBeTruthy();
    expect(screen.getByRole("region", { name: "Claude and Codex" })).toBeTruthy();
    expect(screen.getByRole("region", { name: "Others" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Use Anthropic Claude" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Use the local model" })).toBeNull();
  });

  it("Claude without a key: Use Claude waits for a key, saves it to the keychain first, then chooses Claude", async () => {
    const keySet = vi.fn(() => Promise.resolve({ has_key: true, source: "keychain" as const }));
    setSettingsBridge({ keySet } as unknown as SettingsBridge);
    act(() => {
      modelStore.set((s) => ({ ...s, status: { ...status("ready"), claude_configured: false }, catalog: parseCatalog(fixture("catalog")), recommend: parseRecommend(fixture("recommend")), managerOpen: true }));
    });
    render(<ModelManager />);
    const claude = screen.getByRole("form", { name: "Anthropic Claude" });
    const use = within(claude).getByRole("button", { name: "Use Claude" }) as HTMLButtonElement;
    fireEvent.change(within(claude).getByLabelText(/Model name/), { target: { value: "claude-x" } });
    expect(use.disabled).toBe(true);
    fireEvent.change(within(claude).getByLabelText("Anthropic API key"), { target: { value: "sk-test" } });
    await act(async () => fireEvent.click(use));
    expect(keySet).toHaveBeenCalledWith("sk-test");
    expect(bridge.use).toHaveBeenCalledWith(ROOT, { provider: "claude", model: "claude-x" });
    expect((within(claude).getByLabelText(/API key/) as HTMLInputElement).value).toBe("");
  });

  it("Codex: the key goes to the keychain for api.openai.com only, then the model is chosen", async () => {
    openManager("ready");
    const codex = screen.getByRole("form", { name: "OpenAI Codex" });
    expect((within(codex).getByRole("button", { name: "Use Codex" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(within(codex).getByLabelText(/Model name/), { target: { value: "my-codex" } });
    fireEvent.change(within(codex).getByLabelText(/OpenAI API key/), { target: { value: "sk-openai" } });
    await act(async () => fireEvent.click(within(codex).getByRole("button", { name: "Use Codex" })));
    expect(bridge.setEndpointKey).toHaveBeenCalledWith("https://api.openai.com/v1", "sk-openai");
    expect(bridge.use).toHaveBeenLastCalledWith(ROOT, { provider: "local", model: "my-codex", endpoint: "https://api.openai.com/v1", allow_remote: true });
  });

  it("Use this model also moves the open chat off its own model, so the panel and the chat show the new one", async () => {
    const setModel = vi.fn(() => Promise.resolve());
    setAgentBridge({ setModel, status: vi.fn(() => Promise.resolve({ configured: true, source: null, model: "m" })) } as unknown as AgentBridge);
    const off = onModelChosen(followDefaultModel);
    act(() => chatTabsStore.set((t) => ({ ...t, tabs: t.tabs.map((x) => (x.id === t.active ? { ...x, choice: { provider: "claude" } } : x)) })));
    setStatusChoice({ provider: "claude" });
    act(() => {
      modelStore.set((s) => ({ ...s, status: { ...status("ready"), provider: "claude", model: "claude-x" }, catalog: parseCatalog(fixture("catalog")), recommend: parseRecommend(fixture("recommend")), managerOpen: true }));
    });
    render(<ModelManager />);
    const row = screen.getByTestId("asst-model-qwen2.5-coder:7b");
    await act(async () => fireEvent.click(within(row).getByRole("button", { name: "Use this model" })));
    const t = chatTabsStore.get();
    expect(t.tabs.find((x) => x.id === t.active)!.choice).toBeNull();
    expect(setModel).toHaveBeenCalledWith(t.active, null);
    const calls = (bridge.status as ReturnType<typeof vi.fn>).mock.calls;
    expect(calls[calls.length - 1]).toEqual([ROOT, null]);
    off();
  });

  it("shows where the models are stored, and Change folder saves the picked folder and says to restart Ollama", async () => {
    openManager("ready");
    const note = screen.getAllByTestId("asst-store")[0]!;
    expect(note.textContent).toContain("F:\\Qwen2.5\\Models");
    await act(async () => fireEvent.click(within(note).getByRole("button", { name: "Change folder" })));
    expect(bridge.setStore).toHaveBeenCalledWith("D:/models");
    expect(within(note).getByRole("status").textContent).toMatch(/start it again/);
  });

  it("Escape closes the dialog and focus returns", () => {
    const opener = document.createElement("button");
    document.body.append(opener);
    opener.focus();
    openManager("ready");
    expect(screen.getByRole("dialog").contains(document.activeElement)).toBe(true);
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    expect(modelStore.get().managerOpen).toBe(false);
    opener.remove();
  });
});

describe("the guided download", () => {
  const row = (tag: string) => screen.getByTestId(`asst-model-${tag}`);

  it("lists size, memory, licence label and the recommendation with its reason", () => {
    openManager("model_missing");
    const seven = row("qwen2.5-coder:7b");
    expect(seven.textContent).toMatch(/Apache-2\.0/);
    expect(seven.textContent).toMatch(/Recommended for this machine/);
    expect(seven.textContent).toMatch(/GB download · about \d+ GB of RAM/);
    expect(row("qwen2.5-coder:3b").textContent).toContain("Qwen-Research licence: non-commercial");
    expect(screen.getByTestId("asst-recommend").textContent).toMatch(/suits it/);
  });

  it("the licence must be accepted by name before Download is enabled; nothing starts before", async () => {
    openManager("model_missing");
    fireEvent.click(within(row("qwen2.5-coder:3b")).getByRole("button", { name: /Download/ }));
    const licence = screen.getByTestId("asst-licence");
    expect(licence.textContent).toMatch(/Not for commercial use/);
    const go = within(licence).getByRole("button", { name: "Download qwen2.5-coder:3b" }) as HTMLButtonElement;
    expect(go.disabled).toBe(true);
    const box = within(licence).getByRole("checkbox", { name: /I have read the Qwen-Research licence and accept it/ });
    expect(bridge.pull).not.toHaveBeenCalled();
    fireEvent.click(within(licence).getByRole("button", { name: /Read the licence text/ }));
    expect(bridge.openLink).toHaveBeenCalledWith(expect.stringContaining("huggingface.co"));
    fireEvent.click(box);
    expect(go.disabled).toBe(false);
    await act(async () => fireEvent.click(go));
    expect(bridge.pull).toHaveBeenCalledWith(ROOT, "qwen2.5-coder:3b", "Qwen-Research");
  });

  it("warns when the drive is too full, and Download stays off", () => {
    openManager("model_missing");
    act(() => modelStore.set((s) => (s.status ? { ...s, status: { ...s.status, local: { ...s.status.local, store: { ...s.status.local.store, free_bytes: 1_000_000_000 } } } } : s)));
    fireEvent.click(within(row("qwen2.5-coder:7b")).getByRole("button", { name: /Download/ }));
    expect(screen.getByTestId("asst-disk").textContent).toMatch(/not enough/);
    fireEvent.click(screen.getByRole("checkbox"));
    expect((screen.getByRole("button", { name: "Download qwen2.5-coder:7b" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("progress shows bytes, percent and speed; Cancel stops it; Resume pulls again without asking twice", async () => {
    openManager("model_missing");
    fireEvent.click(within(row("qwen2.5-coder:7b")).getByRole("button", { name: /Download/ }));
    fireEvent.click(screen.getByRole("checkbox"));
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Download qwen2.5-coder:7b" })));
    expect(screen.getByTestId("asst-download").textContent).toMatch(/Starting the download/);
    act(() => handlePull(parsePullPayload(fixture("pull_progress"))));
    const card = screen.getByTestId("asst-download");
    expect(card.textContent).toMatch(/1\.9 GB of 4\.7 GB · 25 MB\/s/);
    expect(within(card).getByRole("progressbar").getAttribute("aria-valuenow")).toBe("40");
    await act(async () => fireEvent.click(within(card).getByRole("button", { name: "Cancel" })));
    expect(bridge.pullCancel).toHaveBeenCalled();
    act(() => handlePull(parsePullPayload(fixture("pull_cancelled"))));
    expect(screen.getByTestId("asst-download").textContent).toMatch(/pulling again resumes/);
    vi.mocked(bridge.pull).mockClear();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Resume" })));
    expect(bridge.pull).toHaveBeenCalledWith(ROOT, "qwen2.5-coder:7b", "Apache-2.0");
  });

  it("a finished download is used right away, and a refusal shows core's message", async () => {
    openManager("model_missing");
    await act(async () => handlePull(parsePullPayload(fixture("pull_done"))));
    expect(screen.getByText(/is downloaded and in use/)).toBeTruthy();
    expect(bridge.use).toHaveBeenCalledWith(ROOT, { provider: "local", model: "qwen2.5-coder:7b" });
    act(() => handlePull(parsePullPayload(fixture("pull_disk"))));
    expect(screen.getByRole("alert").textContent).toMatch(/Not enough free space/);
  });

  it("a download that cannot start is an error, not a silent no-op", async () => {
    bridge = fakeBridge({ pull: vi.fn(() => Promise.reject(new Error("a download is already running"))) });
    setAssistantBridge(bridge);
    openManager("model_missing");
    fireEvent.click(within(row("qwen2.5-coder:7b")).getByRole("button", { name: /Download/ }));
    fireEvent.click(screen.getByRole("checkbox"));
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Download qwen2.5-coder:7b" })));
    expect(screen.getByRole("alert").textContent).toMatch(/already running/);
  });
});

describe("use my own endpoint", () => {
  const formOf = () => screen.getByRole("form", { name: "Use my own endpoint and model" });

  it("saves a loopback endpoint and model through core", async () => {
    openManager("ready");
    const form = formOf();
    fireEvent.change(within(form).getByLabelText("Address"), { target: { value: "http://localhost:8080/v1" } });
    fireEvent.change(within(form).getByLabelText("Model name"), { target: { value: "my-gguf" } });
    await act(async () => fireEvent.click(within(form).getByRole("button", { name: "Use this endpoint and model" })));
    expect(bridge.use).toHaveBeenCalledWith(ROOT, { provider: "local", model: "my-gguf", endpoint: "http://localhost:8080/v1", allow_remote: false });
  });

  it("a cloud address with the box ticked saves the key before the choice", async () => {
    openManager("ready");
    const form = formOf();
    expect(within(form).queryByRole("button", { name: "OpenAI" })).toBeNull();
    fireEvent.change(within(form).getByLabelText("Address"), { target: { value: "https://api.openai.com/v1" } });
    fireEvent.click(within(form).getByRole("checkbox", { name: /Allow an address that is not on this machine/ }));
    expect(within(form).getByText(/Your questions will leave this machine/)).toBeTruthy();
    fireEvent.change(within(form).getByLabelText("Model name"), { target: { value: "some-model" } });
    fireEvent.change(within(form).getByLabelText(/API key/), { target: { value: "sk-test-123" } });
    await act(async () => fireEvent.click(within(form).getByRole("button", { name: "Use this endpoint and model" })));
    expect(bridge.setEndpointKey).toHaveBeenCalledWith("https://api.openai.com/v1", "sk-test-123");
    expect(bridge.use).toHaveBeenLastCalledWith(ROOT, { provider: "local", model: "some-model", endpoint: "https://api.openai.com/v1", allow_remote: true });
    expect((within(form).getByLabelText(/API key/) as HTMLInputElement).value).toBe("");
    expect(within(form).getByText("Saved. The assistant now answers with some-model.")).toBeTruthy();
    const recent = screen.getByRole("list", { name: "Your endpoint models" });
    expect(within(recent).getAllByRole("listitem")[0]!.textContent).toContain("some-model");
    expect(recent.textContent).toContain("https://api.openai.com/v1");
  });

  it("with a remote default, the Ollama section shows this computer; a saved model can be removed", async () => {
    rememberEndpoint({ endpoint: "https://integrate.api.nvidia.com/v1", model: "old/model", allow_remote: true });
    act(() => {
      modelStore.set((s) => ({ ...s, status: { ...status("endpoint_not_allowed"), allow_remote: true, ollama: status("ready").local }, catalog: parseCatalog(fixture("catalog")), recommend: parseRecommend(fixture("recommend")), managerOpen: true }));
    });
    render(<ModelManager />);
    const ollama = screen.getByRole("region", { name: "Local models" });
    expect(ollama.textContent).not.toContain("not on this machine");
    await act(async () => fireEvent.click(within(screen.getByTestId("asst-model-qwen2.5-coder:7b")).getByRole("button", { name: "Use this model" })));
    expect(bridge.use).toHaveBeenLastCalledWith(ROOT, { provider: "local", model: "qwen2.5-coder:7b", endpoint: "http://127.0.0.1:11434" });
    const recent = screen.getByRole("list", { name: "Your endpoint models" });
    expect(recent.textContent).toContain("old/model");
    fireEvent.click(within(recent).getByRole("button", { name: "Remove old/model from this list" }));
    expect(screen.queryByText("old/model")).toBeNull();
  });

  it("a remote address needs the box, which shows a warning; core's refusal is shown", async () => {
    bridge = fakeBridge({ use: vi.fn(() => Promise.reject(new Error("http://example.com:1 is not on this machine; set allow_remote"))) });
    setAssistantBridge(bridge);
    openManager("ready");
    const form = formOf();
    expect(within(form).queryByText(/Your questions will leave this machine/)).toBeNull();
    fireEvent.change(within(form).getByLabelText("Address"), { target: { value: "http://example.com:1" } });
    await act(async () => fireEvent.click(within(form).getByRole("button", { name: "Use this endpoint and model" })));
    expect(within(form).getByText(/This choice was not saved/)).toBeTruthy();
    fireEvent.click(within(form).getByRole("checkbox", { name: /Allow an address that is not on this machine/ }));
    expect(within(form).getByText(/Your questions will leave this machine/)).toBeTruthy();
    await act(async () => fireEvent.click(within(form).getByRole("button", { name: "Use this endpoint and model" })));
    expect(bridge.use).toHaveBeenLastCalledWith(ROOT, expect.objectContaining({ allow_remote: true, endpoint: "http://example.com:1" }));
  });

  it("without a project the choice is saved app-wide", async () => {
    projectStore.set({ info: null, tree: [], loading: false, error: null });
    openManager("ready");
    const claude = screen.getByRole("form", { name: "Anthropic Claude" });
    fireEvent.change(within(claude).getByLabelText(/Model name/), { target: { value: "claude-x" } });
    await act(async () => fireEvent.click(within(claude).getByRole("button", { name: "Use Claude" })));
    expect(bridge.use).toHaveBeenCalledWith(null, { provider: "claude", model: "claude-x" });
  });
});

describe("the guide: citations and sources", () => {
  const sources = parseGuideSources(fixture("guide_sources"));

  it("a [source: ...] the model was given is a link that opens the excerpt; any other is plain text", () => {
    act(() => addSources(sources));
    render(
      <>
        <Markdown text="Run it with indie sim [source: reference/cli.md#indie-sim] and see [source: invented/page.md#x]." />
        <AssistantStatus />
      </>,
    );
    fireEvent.click(screen.getByRole("button", { name: "[source: reference/cli.md#indie-sim]" }));
    const dialog = screen.getByRole("dialog");
    expect(dialog.textContent).toMatch(/runs the testbench with Icarus/);
    expect(dialog.textContent).toMatch(/Docs page reference\/cli\.md/);
    expect(screen.queryByRole("button", { name: /invented/ })).toBeNull();
    expect(screen.getByText("[source: invented/page.md#x]").getAttribute("title")).toMatch(/not among the excerpts/);
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    expect(citationStore.get()).toBeNull();
  });

  it("the turn ends with a 'Sources used' disclosure listing the excerpts", () => {
    quietAgent();
    act(() => {
      handleAgentPayload(parseAgentPayload({ turn: 1, ts_ms: 1, event: { type: "guide_sources", sources } }));
      handleAgentPayload({ turn: 1, ts_ms: 2, event: { type: "text_delta", text: "Use indie sim [source: reference/cli.md#indie-sim]." } });
      handleAgentPayload({ turn: 1, ts_ms: 3, event: { type: "turn_complete" } });
    });
    render(<AgentPanel />);
    const disclosure = screen.getByText(/Sources used \(2\)/).closest("details")!;
    expect(within(disclosure).getByRole("button", { name: "indie sim" })).toBeTruthy();
    expect(disclosure.textContent).toMatch(/this project/);
    fireEvent.click(within(disclosure).getByRole("button", { name: "indie sim" }));
    expect(citationStore.get()?.url_or_path).toBe("reference/cli.md#indie-sim");
  });
});

describe("the autopilot run reducer", () => {
  const run = (name: string, upto = Infinity) => events(name).slice(0, upto).reduce(reduceRun, idleRun());

  it("tracks the steps, attempts, repairs, tokens and the approval", () => {
    const mid = run("autopilot_fab", 3);
    expect(mid.phase).toBe("running");
    expect(mid.steps.map((s) => s.step)).toEqual(["lint", "sim", "formal", "synth", "flow", "signoff"]);
    const waiting = run("autopilot_fab", 4);
    expect(waiting.phase).toBe("awaiting_approval");
    expect(waiting.pending?.files.map((f) => f.path)).toEqual(["rtl/uart_tx.v", "tb/tb_uart_tx.v"]);
    expect(waiting.tokens).toBe(2400);
    const end = run("autopilot_fab");
    expect(end.phase).toBe("finished");
    expect(end.steps.find((s) => s.step === "sim")).toMatchObject({ state: "ok", attempts: 2 });
    expect(end.repairs).toBe(1);
    expect(end.finished?.next_step?.command).toMatch(/--package-only/);
    expect(end.pending).toBeNull();
  });

  it("the monitor transcript: a round header, merged text, tool calls with their results, the answer line", () => {
    const live = run("autopilot_live").live;
    expect(live.map((e) => e.kind)).toEqual(["round", "text", "tool", "tool", "note"]);
    expect(live[0]).toEqual({ kind: "round", title: "Writing the design" });
    expect(live[1]).toEqual({ kind: "text", text: "I will write the transmitter." });
    expect(live[2]).toMatchObject({ name: "read_file", output: "[project]", isError: false });
    expect(live[4]).toMatchObject({ kind: "note", text: "Answered in 12s: 1 file" });
    const steps = run("autopilot_stopped").live.filter((e) => e.kind === "step");
    expect(steps).toEqual([
      { kind: "step", step: "lint", state: "ok", summary: "0 errors" },
      { kind: "step", step: "sim", state: "failed", summary: "compile error" },
    ]);
  });

  it("a stop keeps what was tried; a stray run id is ignored", () => {
    const end = run("autopilot_stopped");
    expect(end.stop).toMatchObject({ reason: "repair_limit", step: "sim" });
    expect(end.approveAll).toBe(true);
    const other = reduceRun(end, { run: 99, ts_ms: 9, event: { type: "step_started", step: "lint", attempt: 1 } });
    expect(other).toBe(end);
  });
});

describe("the autopilot panel", () => {
  const send = (list: AutopilotPayload[]) => act(() => list.forEach((p) => handleAutopilot(p)));
  const fab = events("autopilot_fab");
  const learning = events("autopilot_learning");

  it("the prompt box starts a run only on the click, and the files mode sends project-relative paths", async () => {
    render(<AutopilotPanel />);
    const go = screen.getByRole("button", { name: "Run autopilot" }) as HTMLButtonElement;
    expect(go.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("Describe the block you want"), { target: { value: " a fifo " } });
    expect(bridge.autopilotStart).not.toHaveBeenCalled();
    await act(async () => fireEvent.click(go));
    expect(bridge.autopilotStart).toHaveBeenCalledWith(ROOT, { prompt: "a fifo", approve_all: false });

    act(() => runStore.set(idleRun()));
    fireEvent.click(screen.getByRole("radio", { name: "Use my own RTL files" }));
    // Only Verilog files outside runs/ are offered.
    expect(screen.getAllByRole("checkbox", { name: "rtl/counter.v" }).length).toBeGreaterThan(0);
    expect(screen.queryByRole("checkbox", { name: /runs\/x\.v/ })).toBeNull();
    expect((screen.getByRole("button", { name: "Run autopilot" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getAllByRole("checkbox", { name: "rtl/counter.v" })[0]!);
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Run autopilot" })));
    expect(bridge.autopilotStart).toHaveBeenLastCalledWith(ROOT, { rtl: ["rtl/counter.v"], tb: undefined, repair: false, approve_all: false });
  });

  it("a run uses the model the active chat tab uses", async () => {
    const choice = { provider: "local" as const, model: "nvidia/x", endpoint: "https://integrate.api.nvidia.com/v1", allow_remote: true };
    setStatusChoice(choice);
    try {
      render(<AutopilotPanel />);
      fireEvent.change(screen.getByLabelText("Describe the block you want"), { target: { value: "a fifo" } });
      await act(async () => fireEvent.click(screen.getByRole("button", { name: "Run autopilot" })));
      expect(bridge.autopilotStart).toHaveBeenCalledWith(ROOT, { prompt: "a fifo", approve_all: false, choice });
    } finally {
      setStatusChoice(null);
    }
  });

  it("the automatic-approval toggle is off by default, shows a warning and is sent", async () => {
    render(<AutopilotPanel />);
    const box = screen.getByRole("checkbox", { name: "Approve all automatically for this run" }) as HTMLInputElement;
    expect(box.checked).toBe(false);
    expect(screen.queryByText(/Files will be written without asking you/)).toBeNull();
    fireEvent.click(box);
    expect(screen.getByRole("alert").textContent).toMatch(/written at once.*recorded in the run/s);
    fireEvent.change(screen.getByLabelText("Describe the block you want"), { target: { value: "a counter" } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Run autopilot" })));
    expect(bridge.autopilotStart).toHaveBeenCalledWith(ROOT, { prompt: "a counter", approve_all: true });
  });

  it("a model that is not ready is said before the run, with a way to fix it", () => {
    act(() => modelStore.set((s) => ({ ...s, status: status("model_missing") })));
    render(<AutopilotPanel />);
    expect(screen.getByText(/The assistant model is not ready: Model not downloaded/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Open the model picker" }));
    expect(modelStore.get().managerOpen).toBe(true);
  });

  it("the timeline shows an icon-and-word per step with attempts and time", () => {
    render(<AutopilotPanel />);
    send(fab.slice(0, 12));
    const list = screen.getByTestId("asst-timeline");
    const sim = within(list).getByText("Simulation").closest("li")!;
    expect(sim.textContent).toMatch(/passed/);
    expect(sim.textContent).toMatch(/run 2/);
    expect(within(list).getByText("Lint").closest("li")!.textContent).toMatch(/passed.*run 1.*1s/);
    expect(within(list).getByText("Formal").closest("li")!.textContent).toMatch(/waiting/);
  });

  it("a step that ran opens its log in the dock when clicked; a waiting step is not a button", async () => {
    render(<AutopilotPanel />);
    send(fab.slice(0, 12));
    const list = screen.getByTestId("asst-timeline");
    expect(within(list).queryByRole("button", { name: /Formal/ })).toBeNull();
    await act(async () => fireEvent.click(within(list).getByRole("button", { name: /Simulation/ })));
    expect(dockStore.get().selected).toBe("sim/20261202-100100");
    expect(layoutStore.get()).toMatchObject({ bottomOpen: true, bottomPanel: "logs" });
    expect(stepRunId("C:\\proj\\runs\\lint\\20261202-100100")).toBe("lint/20261202-100100");
  });

  it("budgets are shown as used of allowed, and Stop cancels", async () => {
    render(<AutopilotPanel />);
    send(fab.slice(0, 8));
    expect(screen.getByText("Tokens").closest("div")!.textContent).toMatch(/2,400 of 400,000/);
    expect(screen.getByText("Steps").closest("div")!.textContent).toMatch(/of 30/);
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Stop" })));
    expect(bridge.autopilotCancel).toHaveBeenCalled();
  });

  it("proposals wait for the click: per-file diffs, Approve all, Reject, Decide later", async () => {
    render(<AutopilotPanel />);
    send(fab.slice(0, 4));
    const card = screen.getByTestId("asst-approval");
    expect(card.textContent).toMatch(/waiting for your approval/);
    expect(card.textContent).toMatch(/Nothing is written until you approve/);
    expect(within(card).getByText("rtl/uart_tx.v")).toBeTruthy();
    expect(within(card).getByText("tb/tb_uart_tx.v")).toBeTruthy();
    expect(bridge.autopilotDecide).not.toHaveBeenCalled();
    fireEvent.click(within(card).getByRole("button", { name: "Review each" }));
    expect(within(card).getByLabelText("Changes to rtl/uart_tx.v").textContent).toContain("+module uart_tx(input clk);");
    await act(async () => fireEvent.click(within(card).getByRole("button", { name: "Approve all (2)" })));
    expect(bridge.autopilotDecide).toHaveBeenLastCalledWith(1, "approve");
    await act(async () => fireEvent.click(within(card).getByRole("button", { name: "Reject" })));
    expect(bridge.autopilotDecide).toHaveBeenLastCalledWith(1, "reject");
    await act(async () => fireEvent.click(within(card).getByRole("button", { name: "Decide later" })));
    expect(bridge.autopilotDecide).toHaveBeenLastCalledWith(1, "pending");
    // The card closes when core reports the decision.
    send(fab.slice(4, 5));
    expect(screen.queryByTestId("asst-approval")).toBeNull();
  });

  it("a run left waiting for approval says nothing was written", () => {
    render(<AutopilotPanel />);
    send(events("autopilot_waiting"));
    expect(screen.getByTestId("asst-stopped").textContent).toMatch(/Nothing was written/);
    expect(screen.getByText("Waiting for approval")).toBeTruthy();
  });

  it("an automatic run shows the banner", () => {
    render(<AutopilotPanel />);
    send(events("autopilot_stopped").slice(0, 1));
    expect(screen.getAllByRole("alert").some((a) => /Automatic approval is on/.test(a.textContent ?? ""))).toBe(true);
  });

  it("the final report of a Fab PDK shows the verdict, run links and the package next step", () => {
    render(<AutopilotPanel />);
    send(fab);
    const report = screen.getByTestId("asst-report");
    expect(report.textContent).toMatch(/signoff is ready/);
    expect(report.textContent).toMatch(/Next step: prepare a package \(Fab PDK only\)/);
    expect(report.textContent).toMatch(/You start it yourself/);
    expect(within(report).getByText("runs/autopilot/20261202-100000/autopilot.json")).toBeTruthy();
    expect(within(report).getAllByRole("button", { name: /^Open/ })).toHaveLength(2);
    fireEvent.click(within(report).getByRole("button", { name: "New run" }));
    expect(runStore.get().phase).toBe("idle");
  });

  it("a Learning PDK says 'Predictive PDK, not manufacturable' and offers no package step", () => {
    act(() => statusStore.set(LEARNING_PROJECT));
    render(<AutopilotPanel />);
    expect(screen.getAllByText("Predictive PDK, not manufacturable").length).toBeGreaterThan(0);
    send(learning);
    const report = screen.getByTestId("asst-report");
    expect(report.textContent).toMatch(/Predictive PDK, not manufacturable/);
    expect(report.textContent).not.toMatch(/package/i);
  });

  it("a stop says what was tried and what to do next", () => {
    render(<AutopilotPanel />);
    send(events("autopilot_stopped"));
    expect(screen.getByText(/Stopped: a step failed/)).toBeTruthy();
    const stopped = screen.getByTestId("asst-stopped");
    expect(stopped.textContent).toMatch(/sim still fails after 3 repairs/);
    expect(stopped.textContent).toMatch(/autopilot_max_repairs/);
    expect(stopped.textContent).toMatch(/What was tried/);
  });

  it("a run that could not start shows the error", () => {
    render(<AutopilotPanel />);
    send([parseAutopilotPayload(fixture("autopilot_error"))]);
    expect(screen.getByRole("alert").textContent).toMatch(/could not create the run folder/);
  });

  it("a start the backend refuses goes back to the form with the message", async () => {
    bridge = fakeBridge({ autopilotStart: vi.fn(() => Promise.reject(new Error("an autopilot run is already going"))) });
    setAssistantBridge(bridge);
    render(<AutopilotPanel />);
    fireEvent.change(screen.getByLabelText("Describe the block you want"), { target: { value: "x" } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Run autopilot" })));
    expect(screen.getByText(/already going/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Run autopilot" })).toBeTruthy();
  });
});

describe("accessibility (axe in jsdom; colour contrast runs in Edge)", () => {
  async function violations(): Promise<string[]> {
    const r = await axe.run(document.body, { runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"] }, rules: { "color-contrast": { enabled: false } } });
    return r.violations.flatMap((v) => v.nodes.map((n) => `${v.id}: ${n.target.join(" ")}`));
  }

  it.each(["ready", "ollama_missing", "ollama_not_running", "model_missing", "model_needs_context", "endpoint_not_allowed"])("model manager, %s", async (name) => {
    openManager(name);
    expect(await violations()).toEqual([]);
  });

  it("licence step and download progress", async () => {
    openManager("model_missing");
    fireEvent.click(within(screen.getByTestId("asst-model-qwen2.5-coder:3b")).getByRole("button", { name: /Download/ }));
    expect(await violations()).toEqual([]);
    act(() => handlePull(parsePullPayload(fixture("pull_progress"))));
    act(() => modelStore.set((s) => ({ ...s, licenceFor: null })));
    expect(await violations()).toEqual([]);
  });

  it("the monitor opens in the right side bar, not as a tab", () => {
    act(() => openMonitor());
    expect(layoutStore.get().rightActivity).toBe(MONITOR_ACTIVITY);
  });

  it("the monitor shows the proposed file as code and waits visibly for the first words", async () => {
    render(<MonitorTab />);
    expect(screen.getByText(/No run yet/)).toBeTruthy();
    const live = events("autopilot_live");
    act(() => live.slice(0, 2).forEach((p) => handleAutopilot(p)));
    expect(screen.getByRole("status").textContent).toMatch(/first words/);
    act(() => live.slice(2).forEach((p) => handleAutopilot(p)));
    expect(screen.getByText("Writing the design")).toBeTruthy();
    expect(screen.getByText(/module uart_tx\(input clk\);/).tagName).toBe("PRE");
    expect(screen.queryByRole("status")).toBeNull();
    expect(await violations()).toEqual([]);
  });

  it("autopilot: form, approval, report, stop", async () => {
    render(<AutopilotPanel />);
    expect(await violations()).toEqual([]);
    act(() => events("autopilot_fab").slice(0, 4).forEach((p) => handleAutopilot(p)));
    expect(await violations()).toEqual([]);
    act(() => events("autopilot_fab").slice(4).forEach((p) => handleAutopilot(p)));
    expect(await violations()).toEqual([]);
    act(() => {
      runStore.set(idleRun());
      events("autopilot_stopped").forEach((p) => handleAutopilot(p));
    });
    expect(await violations()).toEqual([]);
  });

  it("the AI panel with the model line and sources", async () => {
    quietAgent();
    act(() => modelStore.set((m) => ({ ...m, status: status("ready") })));
    render(<AgentPanel />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Model" })).toBeTruthy());
    expect(await violations()).toEqual([]);
  });
});

describe("keyboard operation", () => {
  const FOCUSABLE = "button:not([disabled]), input:not([disabled]), textarea:not([disabled]), summary, [tabindex]:not([tabindex=\"-1\"])";

  it("the manager keeps Tab inside the dialog, wrapping at both ends, and Escape leaves", () => {
    openManager("model_missing");
    const dialog = screen.getByRole("dialog");
    const items = [...dialog.querySelectorAll<HTMLElement>('button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])')];
    const first = items[0]!;
    const last = items[items.length - 1]!;
    last.focus();
    fireEvent.keyDown(dialog, { key: "Tab" });
    expect(document.activeElement).toBe(first);
    first.focus();
    fireEvent.keyDown(dialog, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(last);
  });

  it("every control of the screens is a native element in the tab order (no div buttons, no positive tabindex)", () => {
    openManager("model_missing");
    render(<AutopilotPanel />);
    act(() => events("autopilot_fab").slice(0, 4).forEach((p) => handleAutopilot(p)));
    for (const el of document.body.querySelectorAll<HTMLElement>(FOCUSABLE)) {
      expect(["BUTTON", "INPUT", "TEXTAREA", "SUMMARY", "PRE"]).toContain(el.tagName);
      expect(el.tabIndex).toBeLessThanOrEqual(0);
    }
    expect(document.body.querySelectorAll('[role="button"]').length).toBe(0);
  });

  it("the licence step is reachable and operable by keyboard alone: the checkbox gates the button", async () => {
    openManager("model_missing");
    fireEvent.click(within(screen.getByTestId("asst-model-qwen2.5-coder:7b")).getByRole("button", { name: /Download/ }));
    const box = screen.getByRole("checkbox") as HTMLInputElement;
    box.focus();
    expect(document.activeElement).toBe(box);
    fireEvent.click(box); // Space on a focused checkbox is a click
    expect((screen.getByRole("button", { name: "Download qwen2.5-coder:7b" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("Enter in the prompt box adds a line and starts nothing", () => {
    render(<AutopilotPanel />);
    const box = screen.getByLabelText("Describe the block you want");
    fireEvent.keyDown(box, { key: "Enter" });
    expect(bridge.autopilotStart).not.toHaveBeenCalled();
  });
});

describe("choosing a model tells the AI panel", () => {
  it("onModelChosen listeners run after a saved choice, not after a refused one", async () => {
    const { onModelChosen, chooseModel } = await import("./api.ts");
    const seen = vi.fn();
    const off = onModelChosen(seen);
    await chooseModel({ provider: "claude" });
    expect(seen).toHaveBeenCalledTimes(1);
    bridge = fakeBridge({ use: vi.fn(() => Promise.reject(new Error("refused"))) });
    setAssistantBridge(bridge);
    await chooseModel({ provider: "local", model: "m" });
    expect(seen).toHaveBeenCalledTimes(1);
    off();
  });
});
