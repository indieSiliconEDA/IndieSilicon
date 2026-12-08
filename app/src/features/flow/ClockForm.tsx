// The clock the flow times against (`[constraints]` of indie.toml), in the Implement Tasks panel:
// pick the top module's clock input and the period, or open indie.toml to write it by hand. Saving
// goes through core (`indie constraints`), then the flow steps are read again.

import { useEffect, useId, useState } from "react";

import { Button, icons } from "../../ui/index.ts";
import { openFile } from "../editor/api.ts";
import { useProjectRoot } from "../project/api.ts";
import "../panel/panel.css";
import { loadFlow, useFlow } from "./api.ts";
import { clockBridge } from "./clockBridge.ts";
import type { ClockInfo } from "./clockBridge.ts";

const mhz = (ns: number): string => `${Number((1000 / ns).toPrecision(4))} MHz`;

export function ClockForm() {
  const root = useProjectRoot();
  const flowInfo = useFlow((s) => s.info); // read again after indie.toml changes (the flow reloads)
  const [info, setInfo] = useState<ClockInfo | null>(null);
  const [editing, setEditing] = useState(false);
  const [port, setPort] = useState("");
  const [period, setPeriod] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const id = useId();

  useEffect(() => {
    if (!root) return;
    let stale = false;
    clockBridge.info(root).then(
      (i) => {
        if (stale) return;
        setInfo(i);
        setPort(i.constraints?.clock_port ?? i.inputs[0] ?? "");
        setPeriod(i.constraints ? String(i.constraints.clock_period_ns) : "10");
      },
      // Unreadable project: the flow's own error above says why; no second copy of it here.
      () => !stale && setInfo(null),
    );
    return () => {
      stale = true;
    };
  }, [root, flowInfo]);

  if (!root || !info) return null;

  const current = info.constraints;
  const ns = Number(period);
  const periodOk = period.trim() !== "" && Number.isFinite(ns) && ns > 0;
  const ready = port.trim() !== "" && periodOk && !busy;
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      await clockBridge.set(root, port.trim(), ns);
      setEditing(false);
      await loadFlow();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  if (current && !editing) {
    return (
      <div className="ws__section clock clock--set">
        <icons.Clock size={14} aria-hidden="true" />
        <span className="clock__text">
          Clock <code>{current.clock_port}</code> · {current.clock_period_ns} ns ({mhz(current.clock_period_ns)})
        </span>
        <Button onClick={() => setEditing(true)} title="Change the clock (indie.toml [constraints])">
          Change
        </Button>
      </div>
    );
  }

  const ports = port && !info.inputs.includes(port) ? [port, ...info.inputs] : info.inputs;
  return (
    <form
      className="ws__section clock pf"
      aria-label="Clock"
      onSubmit={(e) => {
        e.preventDefault();
        if (ready) void save();
      }}
    >
      <h3 className="ws__heading">Clock</h3>
      {!current && <p className="pf-hint">The flow needs a clock to time the design against. Pick the clock input of {info.top} and its period.</p>}
      <div className="clock__fields">
        <div className="pf-field">
          <label htmlFor={`${id}-port`}>Clock input</label>
          {info.inputs.length > 0 ? (
            <select id={`${id}-port`} value={port} onChange={(e) => setPort(e.target.value)}>
              {ports.map((p) => (
                <option key={p} value={p}>
                  {p}
                </option>
              ))}
            </select>
          ) : (
            <input id={`${id}-port`} spellCheck={false} value={port} placeholder="clk" onChange={(e) => setPort(e.target.value)} />
          )}
        </div>
        <div className="pf-field">
          <label htmlFor={`${id}-period`}>Period (ns)</label>
          <input id={`${id}-period`} type="number" min="0" step="any" inputMode="decimal" value={period} onChange={(e) => setPeriod(e.target.value)} aria-describedby={`${id}-mhz`} />
        </div>
      </div>
      <p id={`${id}-mhz`} className="pf-hint">
        {periodOk ? `${mhz(ns)}. A longer period is easier to meet.` : "Enter the period in nanoseconds, above 0 (10 ns is 100 MHz)."}
      </p>
      {error && (
        <p className="pf-error" role="alert">
          {error}
        </p>
      )}
      <div className="clock__actions">
        <Button variant="primary" disabled={!ready} onClick={() => void save()}>
          {busy ? "Saving..." : "Save clock"}
        </Button>
        {current && (
          <Button onClick={() => (setEditing(false), setError(null))} disabled={busy}>
            Cancel
          </Button>
        )}
        <Button variant="ghost" onClick={() => void openFile("indie.toml")} title="Write [constraints] in indie.toml yourself">
          Edit indie.toml
        </Button>
      </div>
    </form>
  );
}
