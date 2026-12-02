// Rule 5 (CLAUDE.md) for the assistant screens: a Learning PDK (asap7, nangate45, gt2n, osu025) never meets tapeout or
// "manufacturing-ready" wording. 1. A sweep of this feature's source. 2. Every autopilot state with a Learning PDK
// (even when the event stream wrongly carried a package step) is rendered and scanned, text and attributes.
// "Predictive PDK, not manufacturable" is the correct Learning wording, so only the ready/tapeout senses are matched.

import { act, cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { projectStore } from "../project/api.ts";
import { statusStore } from "../stages/api.ts";
import { LEARNING_PROJECT } from "../stages/fixtures.ts";
import { handleAutopilot, modelStore, resetAssistantState } from "./api.ts";
import { AutopilotPanel } from "./AutopilotPanel.tsx";
import { setAssistantBridge } from "./bridge.ts";
import type { AssistantBridge } from "./bridge.ts";
import { ModelManager } from "./ModelManager.tsx";
import { ModelStatusLine } from "./ModelStatusLine.tsx";
import { parseAutopilotPayload, parseCatalog, parseModelStatus, parseRecommend } from "./parse.ts";
import type { AutopilotPayload } from "./types.ts";

const FORBIDDEN = /tape-?out|manufacturing[- ]ready|ready (for|to) (fab|production|manufactur|tape)|fab[- ]ready|production[- ]ready|\bshuttle\b|manufactur(?!able)/i;

const sources = import.meta.glob(["./*.ts", "./*.tsx", "!./*.test.*"], { eager: true, query: "?raw", import: "default" }) as Record<string, string>;
const fixtures = import.meta.glob("./fixtures/*.json", { eager: true, import: "default" });
const fx = (n: string): unknown => fixtures[`./fixtures/${n}.json`];
const events = (n: string): AutopilotPayload[] => (fx(n) as unknown[]).map(parseAutopilotPayload);

describe("source sweep", () => {
  it("no assistant source says tapeout, shuttle or manufacturing-ready", () => {
    expect(Object.keys(sources).length).toBeGreaterThan(8);
    const hits = Object.entries(sources).flatMap(([file, text]) =>
      text
        .split(/\r?\n/)
        .filter((l) => !/^\s*(\/\/|\*|\/\*)/.test(l) && FORBIDDEN.test(l))
        .map((l) => `${file}: ${l.trim()}`),
    );
    expect(hits).toEqual([]);
  });
});

/** All the text a user can read or hear: text nodes plus title, aria-label, placeholder and alt. */
function surface(): string {
  const attrs = [...document.body.querySelectorAll("[title], [aria-label], [placeholder], [alt]")].flatMap((e) => ["title", "aria-label", "placeholder", "alt"].map((a) => e.getAttribute(a) ?? ""));
  return [document.body.textContent ?? "", ...attrs].join("\n");
}

beforeEach(() => {
  resetAssistantState();
  setAssistantBridge({} as AssistantBridge);
  projectStore.set({ info: { name: "counter", root: "C:/proj", top: "counter", backends: [] }, tree: [], loading: false, error: null });
  act(() => statusStore.set(LEARNING_PROJECT));
});

afterEach(() => {
  cleanup();
  projectStore.set({ info: null, tree: [], loading: false, error: null });
});

describe("render sweep with a Learning PDK", () => {
  it("the autopilot form, every step of a run, and the final report", () => {
    render(<AutopilotPanel />);
    expect(surface()).toContain("Predictive PDK, not manufacturable");
    expect(surface().match(FORBIDDEN)).toBeNull();
    const run = events("autopilot_learning");
    for (let i = 1; i <= run.length; i++) {
      act(() => handleAutopilot(run[i - 1]!));
      expect(surface().match(FORBIDDEN), `after event ${i}: ${run[i - 1]!.event.type}`).toBeNull();
    }
    expect(surface()).toContain("Predictive PDK, not manufacturable");
  });

  it("a package step in the stream of a Learning run is not shown", () => {
    render(<AutopilotPanel />);
    const run = events("autopilot_learning");
    const last = run[run.length - 1]!;
    if (last.event.type !== "finished") throw new Error("fixture changed");
    const wrong = { ...last, event: { ...last.event, next_step: { command: "indie tapeout x --package-only", note: "prepares a package" } } };
    act(() => [...run.slice(0, -1), wrong].forEach((p) => handleAutopilot(p)));
    expect(surface()).not.toMatch(/package/i);
    expect(surface().match(FORBIDDEN)).toBeNull();
  });

  it("stopped and waiting runs", () => {
    for (const name of ["autopilot_stopped", "autopilot_waiting"]) {
      cleanup();
      resetAssistantState();
      render(<AutopilotPanel />);
      act(() => events(name).forEach((p) => handleAutopilot(p)));
      expect(surface().match(FORBIDDEN), name).toBeNull();
    }
  });

  it("the model line and manager in every state", () => {
    vi.stubGlobal("navigator", navigator);
    for (const n of ["ready", "ollama_missing", "ollama_not_running", "model_missing", "model_needs_context", "endpoint_not_allowed", "claude"]) {
      cleanup();
      act(() => modelStore.set((s) => ({ ...s, status: parseModelStatus(fx(`status_${n}`)), catalog: parseCatalog(fx("catalog")), recommend: parseRecommend(fx("recommend")), managerOpen: true })));
      render(
        <>
          <ModelStatusLine />
          <ModelManager />
        </>,
      );
      expect(surface().match(FORBIDDEN), n).toBeNull();
    }
  });
});
