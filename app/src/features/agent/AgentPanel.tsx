import { useEffect, useRef, useState } from "react";

import { relativeTo } from "../../core/paths.ts";
import { useStore } from "../../core/store.ts";
import { Button, ProgressBar, icons } from "../../ui/index.ts";
import { openModelManager, recentEndpointsStore, useModel } from "../assistant/api.ts";
import type { ModelChoice } from "../assistant/types.ts";
import { cloudHost, here } from "../assistant/view.ts";
import { ModelButton, ModelStatusLine } from "../assistant/ModelStatusLine.tsx";
import { SourcesUsed } from "../assistant/Sources.tsx";
import { Notice } from "../panel/Notice.tsx";
import { useProblems } from "../problems/api.ts";
import { useProjectRoot } from "../project/api.ts";
import { closeTab, deleteSavedChat, newTab, openSavedChat, refreshChatHistory, setTabModel, showChatHistory, switchTab, useChatHistory, useChatTabs } from "./api.ts";
import { draftStore, slashSuggestion, explainProblem, explainRun, refreshStatus, resetChat, sendDraft, sendMessage, stopTurn, useAgent, useDraft, useFailedRun } from "./api.ts";
import type { ChatItem } from "./chat.ts";
import { EditCard } from "./EditCard.tsx";
import { Markdown } from "./markdown.tsx";
import { PrivacyPreview } from "./Privacy.tsx";
import { ToolCard } from "./ToolCard.tsx";

const SUGGESTIONS = ["Why did the last run fail?", "Review my top module for bugs", "Write a testbench for the top module"];

const NOTICE_ICON = { info: icons.Info, error: icons.CircleX } as const;

/** No model can answer yet. Every kind of provider is offered on equal terms; none is preselected. */
export function NoKeyState() {
  const statusError = useAgent((s) => s.statusError);
  const status = useAgent((s) => s.status);
  return (
    <div className="agent-empty agent-nokey" data-testid="agent-no-key">
      <icons.Bot size={28} aria-hidden="true" className="agent-empty__icon" />
      <h3>Connect a model</h3>
      <p>The assistant needs a model to answer. Choose one:</p>
      <ul className="agent-nokey__list">
        <li>
          <strong>On this computer</strong>: a free model through Ollama. Nothing leaves your machine.
        </li>
        <li>
          <strong>Another provider</strong>: any server that speaks the OpenAI chat API, with your own API key (under Other).
        </li>
        <li>
          <strong>Anthropic Claude</strong>: with your own API key (<span className="agent-mono">indie auth login</span> also saves one).
        </li>
      </ul>
      <p className="agent-muted">API keys are stored in your operating system's keychain.</p>
      {(statusError || status?.error) && (
        <Notice kind="error" title="The assistant status could not be read." next="Check the setup, then check again.">
          {statusError ?? status?.error}
        </Notice>
      )}
      <div className="agent-nokey__actions">
        <Button variant="primary" onClick={openModelManager}>
          Choose a model
        </Button>
        <Button onClick={() => void refreshStatus()}>Check again</Button>
      </div>
    </div>
  );
}

const tabNumber = (id: string): string => (id === "main" ? "1" : (id.split("-")[1] ?? id));

/** The chat tabs: each is its own conversation, and may use its own model. */
function ChatTabs() {
  const { tabs, active } = useChatTabs();
  return (
    <nav className="agent-tabs" aria-label="Chats">
      {tabs.map((t) => (
        <span key={t.id} className="agent-tab" data-active={t.id === active ? "true" : undefined}>
          <button type="button" className="agent-tab__btn" aria-current={t.id === active ? "page" : undefined} onClick={() => switchTab(t.id)}>
            Chat {tabNumber(t.id)}
          </button>
          {tabs.length > 1 && (
            <Button variant="icon" label={`Close chat ${tabNumber(t.id)}`} onClick={() => void closeTab(t.id)}>
              <icons.X size={12} aria-hidden="true" />
            </Button>
          )}
        </span>
      ))}
      <Button variant="icon" label="New chat tab" onClick={newTab}>
        <icons.Plus size={14} aria-hidden="true" />
      </Button>
    </nav>
  );
}

const keyOf = (c: ModelChoice | null): string => (c === null ? "default" : c.provider === "claude" ? "claude" : c.endpoint ? `at:${c.endpoint} ${c.model ?? ""}` : `local:${c.model ?? ""}`);

/** Which model this chat uses: the default, Claude, a model on this computer or the cloud endpoint. */
function TabModel() {
  const { tabs, active } = useChatTabs();
  const choice = tabs.find((t) => t.id === active)?.choice ?? null;
  const ms = useModel((s) => s.status);
  const recent = useStore(recentEndpointsStore);
  const options: { label: string; choice: ModelChoice | null }[] = [
    { label: "Default model", choice: null },
    // Claude is offered once its key is saved (in the model picker); without one it cannot answer.
    ...(ms?.claude_configured ? [{ label: "Anthropic Claude", choice: { provider: "claude" } as ModelChoice }] : []),
    ...(ms ? here(ms).models : []).map((m) => ({ label: `${m} (local)`, choice: { provider: "local" as const, model: m } })),
    ...recent.map((r) => ({ label: `${r.model} (${cloudHost(r.endpoint) ?? r.endpoint})`, choice: { provider: "local" as const, model: r.model, endpoint: r.endpoint, allow_remote: r.allow_remote } })),
  ];
  const host = ms ? cloudHost(ms.local.base_url) : null;
  const configured: ModelChoice | null = ms && host && ms.local.configured_model ? { provider: "local", model: ms.local.configured_model, endpoint: ms.local.base_url, allow_remote: true } : null;
  if (configured && !options.some((o) => keyOf(o.choice) === keyOf(configured))) options.push({ label: `${configured.model} (${host})`, choice: configured });
  if (!options.some((o) => keyOf(o.choice) === keyOf(choice))) options.push({ label: choice?.provider === "claude" ? "Anthropic Claude" : (choice?.model ?? "Custom"), choice });
  return (
    <div className="agent-tabmodel">
      <select id="agent-tab-model" aria-label="Model for this chat" title="Model for this chat" value={keyOf(choice)} onChange={(e) => void setTabModel(options.find((o) => keyOf(o.choice) === e.target.value)?.choice ?? null)}>
        {options.map((o) => (
          <option key={keyOf(o.choice)} value={keyOf(o.choice)}>
            {o.label}
          </option>
        ))}
      </select>
    </div>
  );
}

function Item({ item }: { item: ChatItem }) {
  switch (item.kind) {
    case "user":
      return (
        <div className="agent-msg agent-msg--user">
          <div className="agent-msg__who">You</div>
          <div className="agent-msg__text">{item.text}</div>
        </div>
      );
    case "assistant":
      return (
        <div className="agent-msg agent-msg--assistant">
          <div className="agent-msg__who">
            <icons.Bot size={12} aria-hidden="true" />
            Assistant
          </div>
          <Markdown text={item.text} />
          {item.streaming && <span className="agent-cursor" aria-hidden="true" />}
        </div>
      );
    case "sources":
      return <SourcesUsed sources={item.sources} />;
    case "tool":
      return <ToolCard tool={item} />;
    case "edit":
      return <EditCard id={item.id} />;
    case "notice": {
      const Icon = NOTICE_ICON[item.level];
      return (
        <div className={`agent-notice agent-notice--${item.level}`} role={item.level === "error" ? "alert" : "status"}>
          <Icon size={14} aria-hidden="true" />
          <span>{item.text}</span>
        </div>
      );
    }
  }
}

/** Problems of the latest runs, each with an "Explain" button, and the failed run if any. */
export function ExplainStrip() {
  const problems = useProblems();
  const root = useProjectRoot();
  const failed = useFailedRun();
  const busy = useAgent((s) => s.busy);
  if (problems.length === 0 && !failed) return null;
  const shown = problems.filter((p) => p.severity !== "note").slice(0, 8);
  return (
    <details className="agent-explain">
      <summary>
        Explain this
        <span className="agent-explain__count">{problems.length > 0 ? `${problems.length} problem${problems.length === 1 ? "" : "s"}` : "failed run"}</span>
      </summary>
      {failed && (
        <div className="agent-explain__row">
          <span className="agent-explain__text">
            {failed.op} failed: {failed.summary}
          </span>
          <Button disabled={busy} onClick={() => void explainRun(failed)}>
            Explain run
          </Button>
        </div>
      )}
      {shown.map((p) => (
        <div key={p.id} className="agent-explain__row">
          <span className="agent-explain__text" title={p.message}>
            <span className={`agent-explain__sev agent-explain__sev--${p.severity}`}>{p.severity}</span>
            {p.message}
            {p.file && (
              <span className="agent-muted">
                {" "}
                {root ? relativeTo(root, p.file) : p.file}
                {p.line ? `:${p.line}` : ""}
              </span>
            )}
          </span>
          <Button disabled={busy} onClick={() => void explainProblem(p)}>
            Explain
          </Button>
        </div>
      ))}
    </details>
  );
}

function Composer() {
  const draft = useDraft();
  const busy = useAgent((s) => s.busy);
  const root = useProjectRoot();
  const [showPrivacy, setShowPrivacy] = useState(false);
  const command = slashSuggestion(draft);
  return (
    <div className="agent-composer">
      {showPrivacy && <PrivacyPreview />}
      {command && (
        <p id="agent-slash-hint" className="agent-composer__hint" role="status">
          <span className="agent-composer__cmd">{command.name}</span> {command.hint} · <kbd>Tab</kbd> to complete
        </p>
      )}
      <textarea
        className="agent-composer__input"
        rows={3}
        value={draft}
        placeholder={root ? "Ask about your design. Enter sends, Shift+Enter adds a line." : "Open a project to start."}
        disabled={!root}
        aria-label="Message to the assistant"
        aria-describedby={command ? "agent-slash-hint" : undefined}
        onChange={(e) => draftStore.set(e.target.value)}
        onKeyDown={(e) => {
          // Tab completes a slash command only while the hint shows; otherwise it moves focus as usual.
          if (e.key === "Tab" && !e.shiftKey && command) {
            e.preventDefault();
            draftStore.set(`${command.name} `);
            return;
          }
          if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
            e.preventDefault();
            void sendDraft();
          }
        }}
      />
      <div className="agent-composer__bar">
        <label className="agent-composer__privacy">
          <input type="checkbox" checked={showPrivacy} onChange={(e) => setShowPrivacy(e.target.checked)} />
          What will be sent?
        </label>
        <TabModel />
        {busy ? (
          <Button className="agent-stop" onClick={() => void stopTurn()}>
            <icons.Square size={12} aria-hidden="true" /> Stop
          </Button>
        ) : (
          <Button variant="primary" disabled={!root || !draft.trim()} onClick={() => void sendDraft()}>
            Send
          </Button>
        )}
      </div>
    </div>
  );
}

function Messages() {
  const items = useAgent((s) => s.items);
  const busy = useAgent((s) => s.busy);
  const scroller = useRef<HTMLDivElement | null>(null);
  const stick = useRef(true);

  // Follow the answer while it streams, unless the person scrolled up to read.
  useEffect(() => {
    const el = scroller.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [items]);

  return (
    <div
      className="agent-messages"
      ref={scroller}
      aria-live="polite"
      onScroll={(e) => {
        const el = e.currentTarget;
        stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 32;
      }}
    >
      {items.length === 0 && (
        <div className="agent-empty">
          <icons.MessageSquare size={28} aria-hidden="true" className="agent-empty__icon" />
          <p className="agent-muted">Ask about your design. The assistant can read your files, run lint, sim and synth, and propose edits that you approve here. To build a whole design, type /autopilot and describe it.</p>
          <div className="agent-suggest">
            {SUGGESTIONS.map((s) => (
              <Button key={s} disabled={busy} onClick={() => void sendMessage(s)}>
                {s}
              </Button>
            ))}
          </div>
        </div>
      )}
      {items.map((item) => (
        <Item key={`${item.kind}:${item.id}`} item={item} />
      ))}
    </div>
  );
}

function savedWhen(ms: number): string {
  const d = new Date(ms);
  const sameDay = d.toDateString() === new Date().toDateString();
  return sameDay ? d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }) : d.toLocaleDateString();
}

/** The project's saved chats (ADR-019): open one to continue it, or delete it. */
function ChatHistory() {
  const h = useChatHistory();
  const root = useProjectRoot();
  const [confirm, setConfirm] = useState<string | null>(null);
  useEffect(() => {
    void refreshChatHistory();
  }, [root]);
  return (
    <div className="agent-history" data-testid="chat-history">
      {h.error && <Notice kind="error" title={h.error} />}
      {h.list === null ? (
        <p className="agent-muted">Loading saved chats...</p>
      ) : h.list.length === 0 ? (
        <p className="agent-muted">No saved chats yet. Each chat is saved in this project after every answer.</p>
      ) : (
        <ul className="agent-history__list">
          {h.list.map((c) => (
            <li key={c.id} className="agent-history__row">
              {confirm === c.id ? (
                <>
                  <span className="agent-history__ask">Delete this chat?</span>
                  <Button variant="primary" onClick={() => void deleteSavedChat(c.id).then(() => setConfirm(null))}>
                    Delete
                  </Button>
                  <Button variant="ghost" onClick={() => setConfirm(null)}>
                    Cancel
                  </Button>
                </>
              ) : (
                <>
                  <button type="button" className="agent-history__open" onClick={() => void openSavedChat(c.id)} title="Continue this chat">
                    <span className="agent-history__title">{c.title}</span>
                    <span className="agent-muted">
                      {savedWhen(c.updated_ms)} · {c.model}
                    </span>
                  </button>
                  <Button variant="icon" label={`Delete chat: ${c.title}`} onClick={() => setConfirm(c.id)}>
                    <icons.Trash2 size={14} aria-hidden="true" />
                  </Button>
                </>
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

/** The AI side panel (secondary side bar). */
export function AgentPanel() {
  const status = useAgent((s) => s.status);
  const busy = useAgent((s) => s.busy);
  const hasItems = useAgent((s) => s.items.length > 0);
  const root = useProjectRoot();
  const usage = useAgent((s) => s.usage);
  const historyOpen = useChatHistory().open;

  useEffect(() => {
    void refreshStatus();
  }, [root]);

  return (
    <div className="pv pf agent">
      <ChatTabs />
      <div className="pv__head">
        <h2 className="pv__title" title={status?.model}>
          AI assistant
          {status?.configured && <span className="agent-model"> · {status.model}</span>}
        </h2>
        <ModelButton />
        <Button variant="icon" label="Chat history" aria-pressed={historyOpen} onClick={() => showChatHistory(!historyOpen)}>
          <icons.History size={16} aria-hidden="true" />
        </Button>
        <Button variant="ghost" disabled={!hasItems && !busy} onClick={() => void resetChat()} title="Stop the answer and clear this chat's messages">
          Clear
        </Button>
      </div>
      <ModelStatusLine />
      {historyOpen ? (
        <ChatHistory />
      ) : status === null ? (
        <div className="pv__pad">
          <ProgressBar label="Checking the assistant setup" />
          <p className="agent-muted">Checking the assistant setup...</p>
        </div>
      ) : !status.configured ? (
        <NoKeyState />
      ) : (
        <>
          <ExplainStrip />
          <Messages />
          {usage.input + usage.output > 0 && (
            <div className="agent-usage">
              {usage.input} in · {usage.output} out{usage.cacheRead > 0 ? ` · ${usage.cacheRead} cached` : ""} tokens this chat
            </div>
          )}
          <Composer />
        </>
      )}
    </div>
  );
}
