import { useState } from "react";

import { useStore } from "../../core/store.ts";
import { Button, Dialog, ProgressBar, StatusPill, icons } from "../../ui/index.ts";
import { Notice } from "../panel/Notice.tsx";
import { keyStore, saveKey } from "../settings/api.ts";
import { acceptedLicence, cancelPull, changeModelStore, chooseModel, closeModelManager, forgetEndpoint, rememberEndpoint, modelStore, openLink, prepareContext, readLicence, recentEndpointsStore, refreshModel, saveEndpointKey, startPull, useModel } from "./api.ts";
import type { CatalogModel, LocalStatus, ModelStatus } from "./types.ts";
import { START_COMMANDS, gb, here, localTone, notConnected, privacyLine, providerName, speed, stateOf } from "./view.ts";

function copy(text: string): void {
  try {
    void navigator.clipboard?.writeText(text);
  } catch {
    // The command stays visible and can be selected by hand.
  }
}

/** The one thing to do next, with the words from core and a button for it. Nothing here starts on its own. */
function NextStepCard({ status }: { status: LocalStatus }) {
  const step = status.next_step;
  const prepare = useModel((s) => s.prepare);
  const busy = useModel((s) => s.checking);
  const kind = status.state === "ready" ? "ok" : status.state === "endpoint_not_allowed" ? "error" : "warn";
  return (
    <div className="asst-stack">
      <Notice kind={kind} title={localTone(status.state, false).text}>
        {step.message}
      </Notice>
      {step.action === "open_url" && step.url && (
        <div className="asst-actions">
          <Button variant="primary" onClick={() => void openLink(step.url!)}>
            <icons.ExternalLink size={14} aria-hidden="true" />
            Open the Ollama download page
          </Button>
          <span className="asst-muted">It opens in your browser. IndieSilicon never installs Ollama for you.</span>
        </div>
      )}
      {step.action === "start_ollama" && (
        <ul className="asst-commands" aria-label="Commands that start Ollama">
          {START_COMMANDS.map((c) => (
            <li key={c.command}>
              <span className="asst-muted">{c.label}</span>
              <code className="asst-mono">{c.command}</code>
              <Button variant="ghost" onClick={() => copy(c.command)} title={`Copy ${c.command}`}>
                <icons.Copy size={12} aria-hidden="true" />
                Copy {c.command}
              </Button>
            </li>
          ))}
        </ul>
      )}
      {step.action === "prepare" && step.tag && (
        <div className="asst-stack">
          <p className="asst-muted">
            The assistant sends its tools and your files with every question, which needs a larger context window than Ollama's default. <strong>Prepare context</strong> makes a copy named{" "}
            <span className="asst-mono">{step.tag}-indie</span> with a larger window (the weights are shared, so it takes almost no space) and saves it as the model for this project in indie.toml. The original stays. Nothing is
            created until you press the button.
          </p>
          <div className="asst-actions">
            <Button variant="primary" disabled={prepare.busy} onClick={() => void prepareContext(step.tag!)}>
              {prepare.busy ? "Preparing..." : "Prepare context"}
            </Button>
          </div>
          {prepare.error && (
            <Notice kind="error" title="The copy could not be made.">
              {prepare.error}
            </Notice>
          )}
        </div>
      )}
      {prepare.result && (
        <Notice kind="ok" title="Context prepared.">
          {prepare.result.message}
        </Notice>
      )}
      <div className="asst-actions">
        <Button disabled={busy} onClick={() => void refreshModel()}>
          <icons.RefreshCw size={14} aria-hidden="true" />
          Check again
        </Button>
      </div>
    </div>
  );
}

function StoreNote({ status }: { status: LocalStatus }) {
  const { store } = status;
  const [note, setNote] = useState<string | null>(null);
  const change = () =>
    changeModelStore()
      .then((m) => m && setNote(m))
      .catch((e: unknown) => setNote(`The folder was not changed: ${e instanceof Error ? e.message : String(e)}`));
  return (
    <div className="asst-stack" data-testid="asst-store">
      <p className="asst-muted">
        Models are stored in <span className="asst-mono">{store.path}</span>
        {store.free_bytes != null ? ` (${gb(store.free_bytes)} free)` : ""}.
      </p>
      <div className="asst-actions">
        <Button onClick={() => void change()}>Change folder</Button>
      </div>
      {note && <p className="asst-muted" role="status">{note}</p>}
    </div>
  );
}

function DownloadCard() {
  const pull = useModel((s) => s.pull);
  if (!pull) return null;
  const e = pull.event;
  const r = pull.result;
  return (
    <section className="asst-card" aria-label={`Download of ${pull.tag}`} data-testid="asst-download">
      <h3 className="asst-h">Download: {pull.tag}</h3>
      {pull.running && (
        <>
          <ProgressBar label={`Downloading ${pull.tag}`} value={e?.percent} />
          <p className="asst-muted" aria-live="polite">
            {e ? `${gb(e.bytes_done)} of ${gb(e.bytes_total)}${e.bytes_per_sec ? ` · ${speed(e.bytes_per_sec)}` : ""} · ${e.status}` : "Starting the download..."}
          </p>
          <div className="asst-actions">
            <Button onClick={() => void cancelPull()}>
              <icons.Square size={12} aria-hidden="true" />
              Cancel
            </Button>
            <span className="asst-muted">Cancelling keeps what is already downloaded.</span>
          </div>
        </>
      )}
      {r?.result === "done" && (
        <div className="asst-stack">
          <Notice kind="ok" title={`${pull.tag} is downloaded and in use.`} />
        </div>
      )}
      {r?.result === "cancelled" && (
        <div className="asst-stack">
          <Notice kind="info" title="Download stopped.">
            {r.message}
          </Notice>
          <div className="asst-actions">
            <Button
              variant="primary"
              onClick={() => {
                const id = acceptedLicence(pull.tag);
                if (id) void startPull(pull.tag, id);
                else readLicence(pull.tag);
              }}
            >
              Resume
            </Button>
            <span className="asst-muted">Resuming pulls again; Ollama continues from the finished parts.</span>
          </div>
        </div>
      )}
      {r && r.result !== "done" && r.result !== "cancelled" && (
        <Notice kind="error" title={r.result === "not_enough_disk" ? "Not enough free space." : "The download did not finish."}>
          {r.message}
        </Notice>
      )}
      {pull.error && (
        <Notice kind="error" title="The download could not start.">
          {pull.error}
        </Notice>
      )}
    </section>
  );
}

function Row({ m, status, recommended, fits }: { m: CatalogModel; status: ModelStatus; recommended: boolean; fits: boolean | null }) {
  const installed = here(status).models.includes(m.tag);
  // `ollama` is set only when the model that answers is on another server: then no local row is in use.
  const active = installed && status.provider === "local" && !status.ollama && status.model === m.tag;
  const pulling = useModel((s) => s.pull?.running === true);
  return (
    <li className="asst-model" data-testid={`asst-model-${m.tag}`}>
      <div className="asst-model__main">
        <strong>{m.name}</strong> <span className="asst-mono">{m.tag}</span>
        <div className="asst-pills">
          <StatusPill status={m.licence_class === "non-commercial" ? "warn" : "neutral"}>{m.licence_label}</StatusPill>
          {recommended && <StatusPill status="info">Recommended for this machine</StatusPill>}
          {installed && <StatusPill status="ok">Installed</StatusPill>}
          {active && <StatusPill status="ok">In use</StatusPill>}
          {fits === false && <StatusPill status="warn">May be slow here</StatusPill>}
        </div>
        <p className="asst-muted">
          {gb(m.size_bytes)} download · about {m.ram_gb} GB of RAM, or {m.vram_gb} GB of GPU memory{m.tested ? " · tried with our tools" : ""}
        </p>
      </div>
      <div className="asst-model__act">
        {installed ? (
          <Button disabled={active} onClick={() => void chooseModel({ provider: "local", model: m.tag, endpoint: here(status).base_url })}>
            Use this model
          </Button>
        ) : (
          <Button disabled={!here(status).running || pulling} onClick={() => readLicence(m.tag)} title={here(status).running ? undefined : "Ollama must be running to download a model"}>
            <icons.ArrowDownToLine size={14} aria-hidden="true" />
            Download
          </Button>
        )}
      </div>
    </li>
  );
}

function Catalog({ status }: { status: ModelStatus }) {
  const catalog = useModel((s) => s.catalog);
  const recommend = useModel((s) => s.recommend);
  if (!catalog) return <p className="asst-muted">Loading the model list...</p>;
  const fit = (tag: string) => recommend?.recommendation.alternatives.find((a) => a.tag === tag)?.fits ?? null;
  const hw = recommend?.hardware;
  return (
    <div className="asst-stack">
      <h3 className="asst-h">Models</h3>
      {recommend && (
        <p className="asst-muted" data-testid="asst-recommend">
          {recommend.recommendation.reason} {hw ? `GPU: ${hw.gpu_name ?? "none found"}.` : ""}
        </p>
      )}
      <ul className="asst-models" aria-label="Models you can download">
        {catalog.models.map((m) => (
          <Row key={m.tag} m={m} status={status} recommended={recommend?.recommendation.tag === m.tag} fits={recommend?.recommendation.tag === m.tag ? true : fit(m.tag)} />
        ))}
      </ul>
      <p className="asst-muted">Nothing is downloaded until you press Download and accept the licence. The model list was checked on {catalog.checked}.</p>
    </div>
  );
}

/** Endpoint models saved through Other, newest first, one click to use again. */
function RecentEndpoints({ status }: { status: ModelStatus }) {
  const recent = useStore(recentEndpointsStore);
  if (!recent.length) return null;
  return (
    <ul className="asst-models" aria-label="Your endpoint models">
      {recent.map((r) => {
        const inUse = status.provider === "local" && status.local.base_url === r.endpoint && status.local.configured_model === r.model;
        return (
          <li key={`${r.endpoint} ${r.model}`} className="asst-model">
            <div className="asst-model__main">
              <strong className="asst-mono">{r.model}</strong>
              <div className="asst-pills">{inUse && <StatusPill status="ok">In use</StatusPill>}</div>
              <p className="asst-muted asst-mono">{r.endpoint}</p>
            </div>
            <div className="asst-model__act">
              <Button disabled={inUse} onClick={() => void chooseModel({ provider: "local", model: r.model, endpoint: r.endpoint, allow_remote: r.allow_remote })}>
                Use this model
              </Button>
              <Button variant="icon" label={`Remove ${r.model} from this list`} onClick={() => forgetEndpoint(r.endpoint, r.model)}>
                <icons.X size={14} aria-hidden="true" />
              </Button>
            </div>
          </li>
        );
      })}
    </ul>
  );
}

function Licence({ tag, status }: { tag: string; status: ModelStatus }) {
  const catalog = useModel((s) => s.catalog);
  const [ok, setOk] = useState(false);
  const m = catalog?.models.find((x) => x.tag === tag);
  if (!m) return null;
  const free = here(status).store.free_bytes;
  const tight = free != null && free < m.size_bytes * 1.1;
  return (
    <div className="asst-stack" data-testid="asst-licence">
      <h3 className="asst-h">Licence for {m.name}</h3>
      <p>
        This model is released under <strong>{m.licence_label}</strong>.
      </p>
      {m.licence_class === "non-commercial" && (
        <Notice kind="warn" title="Not for commercial use.">
          {m.licence_label}. Use it for learning and personal projects only.
        </Notice>
      )}
      <div className="asst-actions">
        <Button onClick={() => void openLink(m.licence_url)}>
          <icons.ExternalLink size={14} aria-hidden="true" />
          Read the licence text
        </Button>
      </div>
      <label className="asst-check">
        <input type="checkbox" checked={ok} onChange={(e) => setOk(e.target.checked)} />
        <span>
          I have read the {m.licence_id} licence and accept it for {m.name}.
        </span>
      </label>
      <p className={tight ? "asst-warn" : "asst-muted"} role={tight ? "alert" : undefined} data-testid="asst-disk">
        Download size about {gb(m.size_bytes)}. {free != null ? `Free space where the models are stored: ${gb(free)}.` : "The free space could not be read."}{" "}
        {tight ? `This is not enough: Ollama needs about ${gb(m.size_bytes * 1.1)}. Free some space, or move the store with OLLAMA_MODELS.` : ""}
      </p>
      <StoreNote status={here(status)} />
      <div className="asst-actions">
        <Button onClick={() => readLicence(null)}>Back</Button>
        <Button variant="primary" disabled={!ok || tight} onClick={() => void startPull(m.tag, m.licence_id)}>
          <icons.ArrowDownToLine size={14} aria-hidden="true" />
          Download {m.tag}
        </Button>
      </div>
    </div>
  );
}

function OwnEndpoint({ status }: { status: ModelStatus }) {
  const [endpoint, setEndpoint] = useState(status.local.base_url);
  const [model, setModel] = useState(status.local.configured_model);
  const [remote, setRemote] = useState(false);
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const save = () =>
    void (async () => {
      setBusy(true);
      setDone(null);
      setErr(null);
      try {
        const ok = (!remote || !key.trim() || (await saveEndpointKey(endpoint.trim(), key))) && (await chooseModel({ provider: "local", model: model.trim(), endpoint: endpoint.trim(), allow_remote: remote }));
        if (ok) {
          rememberEndpoint({ endpoint: endpoint.trim(), model: model.trim(), allow_remote: remote });
          setKey("");
          setDone(`Saved. The assistant now answers with ${model.trim()}.`);
        } else {
          setErr(modelStore.get().choiceError);
          modelStore.set((s) => ({ ...s, choiceError: null }));
        }
      } finally {
        setBusy(false);
      }
    })();
  return (
    <form
      className="asst-stack pf"
      aria-label="Use my own endpoint and model"
      onSubmit={(e) => {
        e.preventDefault();
        save();
      }}
    >
      <h3 className="asst-h">Others</h3>
      <p className="asst-muted">Any server that speaks the OpenAI chat API, on this machine or in the cloud. The address and model are saved in this project's indie.toml; an API key goes to your OS keychain.</p>
      <div className="pf-field">
        <label htmlFor="asst-endpoint">Address</label>
        <input id="asst-endpoint" value={endpoint} onChange={(e) => setEndpoint(e.target.value)} placeholder="http://127.0.0.1:11434" spellCheck={false} />
      </div>
      <div className="pf-field">
        <label htmlFor="asst-model">Model name</label>
        <input id="asst-model" value={model} onChange={(e) => setModel(e.target.value)} placeholder="qwen2.5-coder:7b"spellCheck={false} />
      </div>
      <label className="asst-check">
        <input type="checkbox" checked={remote} onChange={(e) => setRemote(e.target.checked)} />
        <span>Allow an address that is not on this machine</span>
      </label>
      {remote && (
        <Notice kind="warn" title="Your questions will leave this machine." role="alert">
          The assistant sends your questions and the project text it reads to that server, under your account there (its prices apply). Use it only for a service you trust.
        </Notice>
      )}
      {remote && (
        <div className="pf-field">
          <label htmlFor="asst-key">API key (stored in your OS keychain, for this address only)</label>
          <input id="asst-key" type="password" autoComplete="off" value={key} onChange={(e) => setKey(e.target.value)} placeholder="leave empty to keep the saved key" spellCheck={false} />
        </div>
      )}
      <div className="asst-actions">
        <Button variant="primary" disabled={busy || !endpoint.trim() || !model.trim()} onClick={save}>
          {busy ? "Saving..." : "Use this endpoint and model"}
        </Button>
      </div>
      {err && !busy && (
        <Notice kind="error" title="This choice was not saved." role="alert">
          {err}
        </Notice>
      )}
      {done && !err && !busy && <Notice kind="ok" title={done} role="status" />}
    </form>
  );
}

const OPENAI = "https://api.openai.com/v1";

/** Claude (Anthropic) and Codex (OpenAI), each with the person's own key. A key is saved before the model is chosen, so a click never leaves the assistant without one. */
function CloudModels({ status }: { status: ModelStatus }) {
  const [claudeKey, setClaudeKey] = useState("");
  const [codexKey, setCodexKey] = useState("");
  const codexInUse = status.provider === "local" && status.local.base_url.replace(/\/+$/, "") === OPENAI;
  const [codexModel, setCodexModel] = useState(codexInUse ? status.local.configured_model : "");
  const [busy, setBusy] = useState<"claude" | "codex" | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const claudeInUse = status.provider === "claude" && status.claude_configured;
  const [claudeModel, setClaudeModel] = useState(status.provider === "claude" ? status.claude_model : "");
  const claudeModelSame = claudeModel.trim() === status.claude_model;
  const takeError = (fallback: string) => {
    setErr(modelStore.get().choiceError ?? fallback);
    modelStore.set((s) => ({ ...s, choiceError: null }));
  };
  const run = (which: "claude" | "codex", work: () => Promise<void>) =>
    void (async () => {
      setBusy(which);
      setErr(null);
      try {
        await work();
      } finally {
        setBusy(null);
      }
    })();
  const pickClaude = () =>
    run("claude", async () => {
      if (claudeKey.trim()) {
        if (!(await saveKey(claudeKey))) return setErr(keyStore.get().message?.text ?? "The key was not saved.");
        setClaudeKey("");
      }
      if (!(await chooseModel({ provider: "claude", model: claudeModel.trim() }))) takeError("Claude was not chosen.");
    });
  const pickCodex = () =>
    run("codex", async () => {
      const model = codexModel.trim();
      const choice = { provider: "local" as const, model, endpoint: OPENAI, allow_remote: true };
      if ((codexKey.trim() && !(await saveEndpointKey(OPENAI, codexKey))) || !(await chooseModel(choice))) return takeError("Codex was not chosen.");
      rememberEndpoint({ endpoint: OPENAI, model, allow_remote: true });
      setCodexKey("");
    });
  return (
    <section className="asst-stack" aria-label="Claude and Codex">
      <h3 className="asst-h">Claude / Codex (cloud, your own API key)</h3>
      <p className="asst-muted">Your questions and the project text the assistant reads go to that company, under your account (its prices apply). Keys are kept in your OS keychain.</p>
      <form
        className="asst-model pf"
        aria-label="Anthropic Claude"
        onSubmit={(e) => {
          e.preventDefault();
          pickClaude();
        }}
      >
        <div className="asst-model__main">
          <strong>Anthropic Claude</strong>
          <div className="asst-pills">
            {status.claude_configured ? <StatusPill status="ok">Key saved</StatusPill> : <StatusPill status="neutral">No key yet</StatusPill>}
            {claudeInUse && <StatusPill status="ok">In use</StatusPill>}
          </div>
          <div className="pf-field">
            <label htmlFor="asst-claude-model">Model name (any model your Anthropic account offers)</label>
            <input id="asst-claude-model" spellCheck={false} value={claudeModel} onChange={(e) => setClaudeModel(e.target.value)} />
          </div>
          <div className="pf-field">
            <label htmlFor="asst-claude-key">{status.claude_configured ? "New API key (leave empty to keep the saved one)" : "Anthropic API key"}</label>
            <input id="asst-claude-key" type="password" autoComplete="off" spellCheck={false} value={claudeKey} onChange={(e) => setClaudeKey(e.target.value)} />
          </div>
        </div>
        <div className="asst-model__act">
          <Button onClick={pickClaude} disabled={busy !== null || !claudeModel.trim() || (!status.claude_configured && !claudeKey.trim()) || (claudeInUse && claudeModelSame && !claudeKey.trim())}>
            {busy === "claude" ? "Saving..." : "Use Claude"}
          </Button>
        </div>
      </form>
      <form
        className="asst-model pf"
        aria-label="OpenAI Codex"
        onSubmit={(e) => {
          e.preventDefault();
          pickCodex();
        }}
      >
        <div className="asst-model__main">
          <strong>OpenAI Codex</strong> <span className="asst-mono">{OPENAI}</span>
          <div className="asst-pills">{codexInUse && <StatusPill status="ok">In use</StatusPill>}</div>
          <div className="pf-field">
            <label htmlFor="asst-codex-model">Model name (as in your OpenAI account; it must support chat completions)</label>
            <input id="asst-codex-model" spellCheck={false} value={codexModel} onChange={(e) => setCodexModel(e.target.value)} />
          </div>
          <div className="pf-field">
            <label htmlFor="asst-codex-key">OpenAI API key (leave empty to keep the saved one)</label>
            <input id="asst-codex-key" type="password" autoComplete="off" spellCheck={false} value={codexKey} onChange={(e) => setCodexKey(e.target.value)} />
          </div>
        </div>
        <div className="asst-model__act">
          <Button onClick={pickCodex} disabled={busy !== null || !codexModel.trim()}>
            {busy === "codex" ? "Saving..." : "Use Codex"}
          </Button>
        </div>
      </form>
      {err && busy === null && (
        <Notice kind="error" title="This choice was not saved." role="alert">
          {err}
        </Notice>
      )}
    </section>
  );
}

function Body({ status }: { status: ModelStatus }) {
  const licenceFor = useModel((s) => s.licenceFor);
  const err = useModel((s) => s.choiceError);
  if (licenceFor) return <Licence tag={licenceFor} status={status} />;
  const pill = stateOf(status);
  return (
    <div className="asst-manager">
      <section className="asst-stack" aria-label="Which model answers">
        <div className="asst-line__row">
          <span>
            Answering now: <strong>{providerName(status)}</strong> {!notConnected(status) && <span className="asst-mono">{status.model || "(no model chosen)"}</span>}
          </span>
          <StatusPill status={pill.tone}>{pill.text}</StatusPill>
        </div>
        <p className="asst-line__privacy">
          <icons.ShieldCheck size={12} aria-hidden="true" />
          {privacyLine(status)}
        </p>
        {err && (
          <Notice kind="error" title="This choice was not saved." role="alert">
            {err}
          </Notice>
        )}
      </section>
      <section className="asst-stack" aria-label="Local models">
        <h3 className="asst-h">Local models (Ollama, on this computer)</h3>
        <NextStepCard status={here(status)} />
        <StoreNote status={here(status)} />
        <DownloadCard />
        <Catalog status={status} />
      </section>
      <CloudModels status={status} />
      <section className="asst-stack" aria-label="Others">
        <RecentEndpoints status={status} />
        <OwnEndpoint status={status} />
      </section>
    </div>
  );
}

/** The model picker: status, next step, the guided download and the own-endpoint form. */
export function ModelManager() {
  const s = useStore(modelStore);
  return (
    <Dialog
      open={s.managerOpen}
      title="Assistant model"
      onClose={closeModelManager}
      footer={
        <Button variant="primary" onClick={closeModelManager}>
          Close
        </Button>
      }
    >
      <div className="asst-wide">
        {s.status ? (
          <Body status={s.status} />
        ) : s.statusError ? (
          <Notice kind="error" title="The assistant status could not be read.">
            {s.statusError}
          </Notice>
        ) : (
          <>
            <ProgressBar label="Checking the assistant" />
            <p className="asst-muted">Checking what is on this machine...</p>
          </>
        )}
      </div>
    </Dialog>
  );
}
