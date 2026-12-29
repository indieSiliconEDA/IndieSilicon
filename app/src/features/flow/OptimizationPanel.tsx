import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Button } from "../../ui/index.ts";

interface Evidence {
  blockers: string[];
  setup_ns: number | null;
  hold_ns: number | null;
  power_mw: number | null;
  area_um2: number | null;
  verification?: Record<string, { ok: boolean; summary: string }>;
}

interface Comparison {
  metrics: Record<string, { delta: number | null }>;
  counts: Record<string, { before: number | null; after: number | null }>;
  checks: Record<string, { before: string | null; after: string | null }>;
}

interface Attempt {
  number: number;
  settings: Record<string, unknown>;
  error: string | null;
  evidence: Evidence | null;
  checkpoint?: { reused: boolean; reason?: string };
}

interface Campaign {
  id: string;
  state: string;
  used_runs: number;
  max_runs: number;
  charged_seconds: number;
  max_seconds: number;
  frontier: number[];
  last_step: string | null;
  worker_error: string | null;
  attempts: Attempt[];
  comparisons?: Record<number, Comparison>;
}

interface Preview {
  digest: string;
  plan: { max_runs: number; max_seconds: number; candidates: Record<string, unknown>[]; verification?: string[] };
}

function metric(value: number | null | undefined, digits: number): string {
  return value == null ? "—" : value.toFixed(digits);
}

const metrics = [
  ["setup_ns", "Setup", "ns"],
  ["hold_ns", "Hold", "ns"],
  ["power_mw", "Power", "mW"],
  ["area_um2", "Cell area", "µm²"],
];

function comparisonRows(comparison: Comparison) {
  return [
    ...metrics.flatMap(([key, label, unit]) => {
      const delta = comparison.metrics[key]?.delta;
      return delta == null ? [] : [`${label} ${delta >= 0 ? "+" : ""}${metric(delta, 3)} ${unit}`];
    }),
    ...Object.entries({ ...comparison.counts, ...comparison.checks }).map(
      ([name, { before, after }]) => `${name} ${before ?? "unavailable"} → ${after ?? "unavailable"}`,
    ),
  ];
}

function request<T>(root: string, kind: string, fields: Record<string, unknown> = {}): Promise<T> {
  return invoke<T>("optimization", { root, action: { kind, ...fields } });
}

export function OptimizationPanel({ root }: { root: string }) {
  const [campaigns, setCampaigns] = useState<Campaign[]>([]);
  const [id, setId] = useState("");
  const [preview, setPreview] = useState<Preview>();
  const [review, setReview] = useState<{ id: string; diff: string }>();
  const [recoveryId, setRecoveryId] = useState<string>();
  const [toolsStopped, setToolsStopped] = useState(false);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let active = true;
    let pending = false;
    const refresh = async () => {
      if (pending) return;
      pending = true;
      try {
        const result = await request<Campaign[]>(root, "list");
        if (active) setCampaigns(result);
      } catch (e) {
        if (active) setError(String(e));
      } finally {
        pending = false;
      }
    };
    void refresh();
    const timer = window.setInterval(() => void refresh(), 3000);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [root]);

  async function perform(operation: () => Promise<unknown>) {
    setBusy(true);
    setError("");
    try {
      await operation();
      setCampaigns(await request<Campaign[]>(root, "list"));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  function control(kind: string, campaign: string, fields: Record<string, unknown> = {}) {
    return perform(() => request(root, kind, { id: campaign, ...fields }));
  }

  return (
    <section className="flow-optimization" aria-label="Physical optimization">
      {error && <div className="vw-notice vw-notice--error" role="alert">{error}</div>}
      <div className="vw-bar">
        <label>Campaign name <input value={id} maxLength={64} onChange={(e) => setId(e.target.value)} /></label>
        <Button disabled={busy || !/^[a-zA-Z0-9_-]+$/.test(id)} onClick={() => void perform(async () => {
          setPreview(await request<Preview>(root, "plan"));
        })}>Preview campaign</Button>
      </div>
      {preview && (
        <div className="flow-opt-section">
          <p>Allow up to {preview.plan.max_runs} runs and {preview.plan.max_seconds / 3600} hours, including confirmation.</p>
          <p>{preview.plan.verification?.length
            ? `Required verification checks ${preview.plan.verification.join(", ")}`
            : "Functional verification is unconfigured."}</p>
          <ul>{preview.plan.candidates.map((settings) => <li key={JSON.stringify(settings)}>{JSON.stringify(settings)}</li>)}</ul>
          <Button variant="primary" disabled={busy || !/^[a-zA-Z0-9_-]+$/.test(id)} onClick={() => void perform(async () => {
            await request(root, "start", { id, digest: preview.digest });
            setPreview(undefined);
          })}>Authorize and start</Button>{" "}
          <Button onClick={() => setPreview(undefined)}>Close preview</Button>
        </div>
      )}
      {campaigns.length === 0 && <p className="flow-opt-section">No recorded campaigns.</p>}
      {campaigns.map((campaign) => (
        <section key={campaign.id} className="flow-opt-section" aria-label={campaign.id}>
          <h3>{campaign.id}</h3>
          <p>{campaign.state.replaceAll("_", " ")} · {campaign.used_runs} of {campaign.max_runs} runs reserved
            {campaign.last_step && <> · {campaign.last_step}</>}</p>
          {campaign.worker_error && <p role="alert">{campaign.worker_error}</p>}
          {campaign.state === "running_or_interrupted" && <Button disabled={busy} onClick={() => void control("pause", campaign.id)}>Pause after trial</Button>}{" "}
          {campaign.state === "paused" && <Button disabled={busy} onClick={() => void control("resume", campaign.id)}>Resume</Button>}{" "}
          {campaign.state === "interrupted" && <Button disabled={busy} onClick={() => {
            setToolsStopped(false);
            setRecoveryId(campaign.id);
          }}>Review recovery</Button>}{" "}
          {["running_or_interrupted", "confirming_or_interrupted", "paused", "planned"].includes(campaign.state)
            && <Button disabled={busy} onClick={() => void control("cancel", campaign.id)}>Cancel campaign</Button>}
          {campaign.attempts.length > 0 && (
            <table className="flow-opt-table">
              <thead><tr><th scope="col">Trial</th><th scope="col">Setup (ns)</th><th scope="col">Hold (ns)</th>
                <th scope="col">Power (mW)</th><th scope="col">Cell area (µm²)</th><th scope="col">Evidence</th></tr></thead>
              <tbody>{campaign.attempts.map((trial) => {
                const e = trial.evidence;
                const eligible = e?.blockers.length === 0;
                const comparison = campaign.comparisons?.[trial.number];
                const changes = comparison ? comparisonRows(comparison) : [];
                return <tr key={trial.number}>
                  <th scope="row">
                    {Object.keys(trial.settings).length === 0 ? "Baseline" : `Trial ${trial.number}`}
                    {campaign.frontier.includes(trial.number) && " · tradeoff"}
                    {Object.keys(trial.settings).length > 0 && <details><summary>Settings</summary><ul>
                      {Object.entries(trial.settings).map(([key, value]) => <li key={key}>{key} = {String(value)}</li>)}
                    </ul></details>}
                  </th>
                  <td>{metric(e?.setup_ns, 3)}</td><td>{metric(e?.hold_ns, 3)}</td>
                  <td>{metric(e?.power_mw, 3)}</td><td>{metric(e?.area_um2, 1)}</td>
                  <td>
                    {eligible ? "Qualified" : trial.error ?? "Blocked"}
                    {trial.checkpoint && <> · {trial.checkpoint.reused ? "Reused checkpoint" : trial.checkpoint.reason}</>}
                    {e && e.blockers.length > 0 && <details><summary>Blockers ({e.blockers.length})</summary><ul>
                      {e.blockers.map((blocker, index) => <li key={index}>{blocker}</li>)}
                    </ul></details>}
                    {e?.verification && Object.keys(e.verification).length > 0 &&
                      <details><summary>Functional verification</summary><ul>
                        {Object.entries(e.verification).map(([name, result]) =>
                          <li key={name}>{name} {result.ok ? "passed" : "failed"}. {result.summary}</li>)}
                      </ul></details>}
                    {changes.length > 0 && <details><summary>Changes from baseline</summary><ul>
                      {changes.map((change) => <li key={change}>{change}</li>)}
                    </ul></details>}
                    {eligible && Object.keys(trial.settings).length > 0 && campaign.state === "waiting_for_selection"
                      && <Button disabled={busy} onClick={() => void control("confirm", campaign.id, { candidate: trial.number })}>Confirm trial {trial.number}</Button>}
                  </td>
                </tr>;
              })}</tbody>
            </table>
          )}
          {campaign.state === "waiting_for_approval" && (
            <Button disabled={busy} onClick={() => void perform(async () => {
              setReview({ id: campaign.id, diff: await request<string>(root, "propose", { id: campaign.id }) });
            })}>Review configuration change</Button>
          )}
        </section>
      ))}
      {recoveryId && (
        <section className="flow-opt-section" aria-label="Campaign recovery">
          <h3>Recover {recoveryId}</h3>
          <p>The interrupted trial will count against the campaign budget.</p>
          <label><input type="checkbox" checked={toolsStopped} onChange={(e) => setToolsStopped(e.target.checked)} />
            I checked that the worker and its EDA processes have stopped, including in WSL.</label>{" "}
          <Button disabled={busy || !toolsStopped} onClick={() => void perform(async () => {
            await request(root, "recover", { id: recoveryId, tools_stopped: true });
            setRecoveryId(undefined);
          })}>Recover campaign</Button>{" "}
          <Button onClick={() => setRecoveryId(undefined)}>Close recovery</Button>
        </section>
      )}
      {review && (
        <section className="flow-opt-section" aria-label="Configuration review">
          <h3>Configuration change for {review.id}</h3>
          <pre>{review.diff}</pre>
          <Button variant="primary" disabled={busy} onClick={() => void perform(async () => {
            await request(root, "apply", { id: review.id, reviewed_diff: review.diff });
            setReview(undefined);
          })}>Approve and apply</Button>{" "}
          <Button onClick={() => setReview(undefined)}>Close review</Button>
        </section>
      )}
    </section>
  );
}
