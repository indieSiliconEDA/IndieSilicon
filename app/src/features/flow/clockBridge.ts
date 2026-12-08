// The Clock form's Tauri bridge (Rust: `flow_clock`, `flow_set_clock` in app/src-tauri/src/flow.rs;
// the CLI is `indie constraints`). Responses are validated; tests swap it with `setClockBridge`.

import { invoke } from "@tauri-apps/api/core";

export interface Clock {
  clock_port: string;
  clock_period_ns: number;
}

export interface ClockInfo {
  top: string;
  constraints: Clock | null;
  /** Input ports of the top module, clock-like names first (empty when they could not be read). */
  inputs: string[];
}

export interface ClockBridge {
  info(root: string): Promise<ClockInfo>;
  /** Writes `[constraints]` in the project's indie.toml; returns what was written. */
  set(root: string, clockPort: string, periodNs: number): Promise<Clock>;
}

async function call(cmd: string, args: Record<string, unknown>): Promise<unknown> {
  try {
    return await invoke(cmd, args);
  } catch (e) {
    throw new Error(e instanceof Error ? e.message : String(e));
  }
}

function parseClock(v: unknown, where: string): Clock {
  const o = v as Record<string, unknown> | null;
  if (!o || typeof o.clock_port !== "string" || typeof o.clock_period_ns !== "number") throw new Error(`${where}: expected clock_port and clock_period_ns`);
  return { clock_port: o.clock_port, clock_period_ns: o.clock_period_ns };
}

export function parseClockInfo(v: unknown): ClockInfo {
  const o = v as Record<string, unknown> | null;
  if (!o || typeof o.top !== "string" || !Array.isArray(o.inputs)) throw new Error("flow_clock: expected top and inputs");
  return {
    top: o.top,
    constraints: o.constraints == null ? null : parseClock(o.constraints, "flow_clock"),
    inputs: o.inputs.filter((x): x is string => typeof x === "string"),
  };
}

export const tauriClockBridge: ClockBridge = {
  info: async (root) => parseClockInfo(await call("flow_clock", { root })),
  set: async (root, clockPort, periodNs) => parseClock(await call("flow_set_clock", { root, clockPort, clockPeriodNs: periodNs }), "flow_set_clock"),
};

let current: ClockBridge = tauriClockBridge;

export function setClockBridge(next: ClockBridge): void {
  current = next;
}

export const clockBridge: ClockBridge = {
  info: (...a) => current.info(...a),
  set: (...a) => current.set(...a),
};
