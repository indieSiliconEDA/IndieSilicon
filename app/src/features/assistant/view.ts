// Words for the model status. Pure display helpers: what is true comes from core (`indie_model::status`).

import type { Status } from "../../ui/index.ts";
import type { LocalStatus, ModelState, ModelStatus } from "./types.ts";

/** `4.7 GB`. */
export function gb(bytes: number): string {
  return `${(bytes / 1e9).toFixed(1)} GB`;
}

/** `25 MB/s`. */
export function speed(bytesPerSec: number): string {
  return `${(bytesPerSec / 1e6).toFixed(bytesPerSec >= 10e6 ? 0 : 1)} MB/s`;
}

/** The host of an address that is not on this machine, or null. */
export function cloudHost(url: string): string | null {
  try {
    const h = new URL(url).hostname.replace(/^\[|\]$/g, "");
    return h === "localhost" || h === "::1" || h.startsWith("127.") ? null : h;
  } catch {
    return null;
  }
}

/** No provider can answer yet: the default (Claude) has no key. Shown as "not connected", without naming a provider. */
export const notConnected = (s: ModelStatus): boolean => s.provider === "claude" && !s.claude_configured;

export const providerName = (s: ModelStatus): string => (notConnected(s) ? "No model connected" : s.provider === "claude" ? "Claude" : (cloudHost(s.local.base_url) ?? "Local"));

/** The state of the local setup, as a pill: the icon and the words carry it. */
export function localTone(state: ModelState, allowRemote: boolean): { tone: Status; text: string } {
  switch (state) {
    case "ready":
      return { tone: "ok", text: "Ready" };
    case "ollama_missing":
      return { tone: "warn", text: "Ollama missing" };
    case "ollama_not_running":
      return { tone: "warn", text: "Ollama not running" };
    case "model_missing":
      return { tone: "warn", text: "Model not downloaded" };
    case "model_needs_context":
      return { tone: "warn", text: "Needs a larger context" };
    case "endpoint_not_allowed":
      return allowRemote ? { tone: "ok", text: "Remote endpoint" } : { tone: "error", text: "Endpoint not allowed" };
  }
}

/** This computer's Ollama: `local`, unless the model that answers is on a remote server. */
export const here = (s: ModelStatus): LocalStatus => s.ollama ?? s.local;

/** The state of the model that answers. */
export function stateOf(s: ModelStatus): { tone: Status; text: string } {
  if (notConnected(s)) return { tone: "neutral", text: "Not connected" };
  if (s.provider === "claude") return { tone: "ok", text: "Key found" };
  return localTone(s.local.state, s.allow_remote);
}

/** Where the questions go. For a loopback local model it says so plainly (nothing leaves the machine). */
export function privacyLine(s: ModelStatus): string {
  if (notConnected(s)) return "Choose a model: one that runs on this computer, or a cloud provider with your own API key.";
  if (s.provider === "claude") return "Your questions go to Anthropic, with your own API key. 'What will be sent?' shows the exact request.";
  if (s.local.state !== "endpoint_not_allowed") return "Runs on this machine. Nothing leaves it.";
  return s.allow_remote ? `Remote endpoint you allowed: your questions and the project text the assistant reads are sent to ${s.local.base_url}.` : `Not contacted: ${s.local.base_url} is not on this machine, and remote servers are off.`;
}

/** The status bar text: who answers right now. Provider and model show only when they can answer; otherwise it asks to connect. */
export function barText(s: ModelStatus | null): string {
  if (!s) return "Assistant: checking";
  if (stateOf(s).tone !== "ok" || !s.model) return "Assistant: not connected (connect)";
  return `Assistant: ${providerName(s)} ${s.model}`;
}

/** Commands that start Ollama, for the copy buttons. */
export const START_COMMANDS: { label: string; command: string }[] = [
  { label: "In a terminal", command: "ollama serve" },
  { label: "Linux, if you installed the service", command: "systemctl start ollama" },
];
