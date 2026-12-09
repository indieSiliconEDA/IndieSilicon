// The signoff page against fixtures of `SignoffReport`. The three `report_*.json` files are
// written by the Rust test `fixtures_match_the_typescript_ones` (app/src-tauri/src/signoff.rs)
// from 7A's real report fixtures, so the shapes here are the ones `indie-signoff` produces.

import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../agent/api.ts", () => ({ askAgent: vi.fn(() => Promise.resolve()) }));

import { askAgent } from "../agent/api.ts";
import { shownGroup } from "./selection.ts";
import { loadSignoff, resetSignoffState, setInputs, signoffStore } from "./api.ts";
import { setSignoffBridge } from "./bridge.ts";
import type { SignoffBridge } from "./bridge.ts";
import { explainCheckMessage } from "./explain.ts";
import { activeCheck, drcRules, groupChecks, staPaths, verdictOf } from "./model.ts";
import { parseReport } from "./parse.ts";
import { SignoffReportView, SignoffView } from "./SignoffView.tsx";
import type { Check, SignoffReport } from "./types.ts";

const fixtures = import.meta.glob("./fixtures/*.json", { eager: true, import: "default" });
const load = (name: string): SignoffReport => parseReport(fixtures[`./fixtures/${name}`]);

const check = (over: Partial<Check> & Pick<Check, "kind" | "status">): Check => ({ summary: "ok", details: null, source_reports: [], ...over });

/** Every kind green, on a PDK that cannot be manufactured: the badge must never show. */
function learningAllGreen(): SignoffReport {
  return {
    run_dir: "/runs/flow/20261130-111347",
    pdk: "asap7",
    pdk_class: "Learning",
    manufacturable: false,
    ready: false,
    blockers: ["the PDK class is Learning: designs on it cannot be manufactured"],
    notes: [],
    checks: (["sta", "drc", "lvs", "antenna", "max_slew_cap_fanout", "ir_drop", "power"] as const).map((kind) => check({ kind, status: "pass", summary: "clean" })),
  };
}

afterEach(() => {
  cleanup();
  vi.mocked(askAgent).mockClear();
  resetSignoffState();
});

describe("parseReport", () => {
  it("reads what Rust writes", () => {
    for (const f of ["report_fail.json", "report_clean.json", "report_learning.json"]) {
      const r = load(f);
      expect(r.checks.length).toBeGreaterThan(0);
    }
  });

  it("rejects an unknown status or kind", () => {
    const r = JSON.parse(JSON.stringify(fixtures["./fixtures/report_fail.json"]));
    r.checks[0].status = "maybe";
    expect(() => parseReport(r)).toThrow(/status/);
    r.checks[0].status = "pass";
    r.checks[0].kind = "magic";
    expect(() => parseReport(r)).toThrow(/kind/);
    expect(() => parseReport(null)).toThrow();
  });
});

describe("model", () => {
  it("makes a card of each kind and lets fail beat not run beat pass", () => {
    const r = load("report_fail.json");
    const groups = groupChecks(r);
    expect(new Set(groups.map((g) => g.kind)).size).toBe(groups.length);
    expect(groups.find((g) => g.kind === "sta")!.checks.length).toBeGreaterThan(1);
    expect(groups.some((g) => g.status === "fail")).toBe(true);
  });

  it("opens the first check that did not pass when no scope is chosen", () => {
    const sta = groupChecks(load("report_fail.json")).find((g) => g.kind === "sta")!;
    expect(activeCheck(sta, undefined).status).not.toBe("pass");
    expect(activeCheck(sta, sta.checks[sta.checks.length - 1]!.scope).scope).toBe(sta.checks[sta.checks.length - 1]!.scope);
  });

  it("shows a real check by default, never the shuttle precheck that signoff does not run", () => {
    const groups = [
      { kind: "drc", status: "pass", checks: [] },
      { kind: "precheck", status: "not_run", checks: [] },
    ] as unknown as ReturnType<typeof groupChecks>;
    expect(shownGroup(groups, null)!.kind).toBe("drc");
    expect(shownGroup(groups, "precheck")!.kind).toBe("precheck");
  });

  it("reads the worst paths with their stages", () => {
    const sta = groupChecks(load("report_fail.json")).find((g) => g.kind === "sta")!;
    const paths = sta.checks.flatMap((c) => staPaths(c, "setup"));
    expect(paths.length).toBeGreaterThan(0);
    expect(paths[0]!.stages.length).toBeGreaterThan(0);
    expect(paths[0]!.stages[0]!.cell).not.toBe("");
  });

  it("never says ready for a learning PDK, even if the report claims it", () => {
    expect(verdictOf({ ...learningAllGreen(), ready: true })).toBe("learning");
    expect(verdictOf({ ...learningAllGreen(), manufacturable: true, ready: true })).toBe("ready");
    expect(verdictOf({ ...learningAllGreen(), manufacturable: true })).toBe("not_ready");
  });
});

describe("readiness banner", () => {
  it("shows no readiness badge or tapeout wording for a learning PDK with all checks green", () => {
    const { container } = render(<SignoffReportView report={learningAllGreen()} />);
    expect(screen.getByRole("heading", { name: "Predictive PDK, not manufacturable" })).toBeTruthy();
    expect(container.textContent).not.toMatch(/manufacturing[- ]ready|tape-?out|ready for/i);
    // The cards are green: the page still must not claim readiness.
    expect(screen.getAllByText(/Pass/).length).toBeGreaterThan(3);
  });

  it("holds even when the report itself says ready", () => {
    const { container } = render(<SignoffReportView report={{ ...learningAllGreen(), ready: true, blockers: [] }} />);
    expect(container.textContent).not.toMatch(/manufacturing[- ]ready/i);
    expect(screen.getByRole("heading", { name: "Predictive PDK, not manufacturable" })).toBeTruthy();
  });

  it("shows Manufacturing-ready only when the core says ready on a manufacturable PDK", () => {
    render(<SignoffReportView report={{ ...learningAllGreen(), pdk: "sky130", pdk_class: "Fab", manufacturable: true, ready: true, blockers: [] }} />);
    expect(screen.getByRole("heading", { name: "Manufacturing-ready" })).toBeTruthy();
  });

  it("lists every blocker of a failing run and not the badge", () => {
    const r = load("report_fail.json");
    expect(r.ready).toBe(false);
    const { container } = render(<SignoffReportView report={r} />);
    expect(screen.getByRole("heading", { name: "Not ready" })).toBeTruthy();
    expect(container.textContent).not.toMatch(/manufacturing[- ]ready/i);
    for (const b of r.blockers) expect(screen.getAllByText(b).length).toBeGreaterThan(0);
  });

  it("shows the real clean run on a learning PDK as not manufacturable", () => {
    const { container } = render(<SignoffReportView report={load("report_learning.json")} />);
    expect(container.textContent).not.toMatch(/manufacturing[- ]ready/i);
  });
});

describe("cards and drill-downs", () => {
  it("opens the first failing card and switches with a click", () => {
    render(<SignoffReportView report={load("report_fail.json")} />);
    const cards = within(screen.getByRole("group", { name: "Checks" })).getAllByRole("button");
    expect(cards.some((c) => c.getAttribute("aria-pressed") === "true")).toBe(true);
    fireEvent.click(within(screen.getByRole("group", { name: "Checks" })).getByRole("button", { name: /^LVS/ }));
    expect(screen.getByRole("region", { name: "LVS details" })).toBeTruthy();
    expect(screen.getByRole("table", { name: "LVS mismatches" })).toBeTruthy();
  });

  it("switches the timing corner and the setup/hold check", () => {
    const r = load("report_fail.json");
    render(<SignoffReportView report={r} />);
    fireEvent.click(within(screen.getByRole("group", { name: "Checks" })).getByRole("button", { name: /^Timing/ }));
    const corner = screen.getByRole("combobox", { name: "Corner" }) as HTMLSelectElement;
    const corners = r.checks.filter((c) => c.kind === "sta").map((c) => c.scope!);
    expect([...corner.options].map((o) => o.value)).toEqual(corners);
    fireEvent.change(corner, { target: { value: corners[corners.length - 1] } });
    expect(corner.value).toBe(corners[corners.length - 1]);
    expect(screen.getByRole("table", { name: "Worst paths" })).toBeTruthy();
    fireEvent.change(screen.getByRole("combobox", { name: /Check/ }), { target: { value: "hold" } });
    expect(screen.getByRole("table", { name: "Worst paths" })).toBeTruthy();
  });

  it("lists the stages of the selected path", () => {
    const r = load("report_fail.json");
    render(<SignoffReportView report={r} />);
    fireEvent.click(within(screen.getByRole("group", { name: "Checks" })).getByRole("button", { name: /^Timing/ }));
    const stages = screen.getByRole("table", { name: "Path stages" });
    expect(within(stages).getAllByRole("row").length).toBeGreaterThan(1);
  });

  it("groups DRC by rule and disables Show in layout until a viewer is wired", () => {
    const report = load("report_fail.json");
    const drc = report.checks.find((c) => c.kind === "drc" && drcRules(c).length > 0)!;
    render(<SignoffReportView report={report} />);
    fireEvent.click(within(screen.getByRole("group", { name: "Checks" })).getByRole("button", { name: /^DRC/ }));
    if (drc.scope) fireEvent.change(screen.getByRole("combobox", { name: "Deck" }), { target: { value: drc.scope } });
    const rules = screen.getByRole("table", { name: "DRC rules" });
    expect(within(rules).getByText(drcRules(drc)[0]!.rule)).toBeTruthy();
    const buttons = screen.getAllByRole("button", { name: "Show in layout" }) as HTMLButtonElement[];
    expect(buttons.length).toBeGreaterThan(0);
    expect(buttons.every((b) => b.disabled && b.title !== "")).toBe(true);
  });

  it("calls the layout callback with the rule and box when one is wired", () => {
    const report = load("report_fail.json");
    const drc = report.checks.find((c) => c.kind === "drc" && drcRules(c).length > 0)!;
    const onShow = vi.fn();
    render(<SignoffReportView report={report} onShowInLayout={onShow} />);
    fireEvent.click(within(screen.getByRole("group", { name: "Checks" })).getByRole("button", { name: /^DRC/ }));
    if (drc.scope) fireEvent.change(screen.getByRole("combobox", { name: "Deck" }), { target: { value: drc.scope } });
    const rule = drcRules(drc)[0]!;
    fireEvent.click(screen.getAllByRole("button", { name: "Show in layout" })[0]!);
    expect(onShow).toHaveBeenCalledWith(rule.rule, rule.locations[0]);
  });

  it("shows no table for a check that did not run", () => {
    const r = learningAllGreen();
    r.checks[1] = check({ kind: "drc", status: "not_run", summary: "report missing" });
    render(<SignoffReportView report={r} />);
    expect(screen.getByText("report missing", { selector: "p" })).toBeTruthy();
    expect(screen.queryByRole("table", { name: "DRC rules" })).toBeNull();
  });
});

describe("virtualised tables", () => {
  it("renders only the rows in view of a thousand DRC rules", () => {
    const rules = Array.from({ length: 1000 }, (_, i) => ({ rule: `rule.${i}`, description: "d", count: 1, locations: [[0, 0, 1, 1]] }));
    const r = learningAllGreen();
    r.checks[1] = check({ kind: "drc", status: "fail", summary: "1000 rules", details: { rules } });
    render(<SignoffReportView report={r} />);
    const table = screen.getByRole("table", { name: "DRC rules" });
    expect(table.getAttribute("aria-rowcount")).toBe("1001");
    expect(within(table).getAllByRole("row").length).toBeLessThan(40);
    expect(within(table).queryByText("rule.999")).toBeNull();
    const body = table.querySelector(".sig-vt__body")!;
    body.scrollTop = 26 * 990;
    fireEvent.scroll(body);
    expect(within(table).getByText("rule.999")).toBeTruthy();
    expect(within(table).queryByText("rule.0")).toBeNull();
  });
});

describe("Explain", () => {
  it("sends the selected check to the agent", () => {
    const r = load("report_fail.json");
    signoffStore.set((s) => ({ ...s, report: r }));
    render(<SignoffReportView report={r} />);
    fireEvent.click(screen.getByRole("button", { name: "Explain" }));
    expect(askAgent).toHaveBeenCalledTimes(1);
    const text = vi.mocked(askAgent).mock.calls[0]![0];
    const shown = activeCheck(groupChecks(r).find((g) => g.status !== "pass")!, undefined);
    expect(text).toContain(shown.summary);
    expect(text).toMatch(/^Why does/);
  });

  it("names the run, the PDK and the reports in the question", () => {
    const r = load("report_fail.json");
    const c = r.checks.find((x) => x.status === "fail")!;
    const text = explainCheckMessage(r, c);
    expect(text).toContain(r.pdk);
    expect(text).toContain(c.summary);
    expect(text).toContain("Flow run id ");
    expect(explainCheckMessage(r, { ...c, status: "not_run" })).toContain("not run");
  });
});

describe("SignoffView", () => {
  let restore: SignoffBridge;
  beforeEach(() => {
    restore = setSignoffBridge({ collect: async () => load("report_fail.json") });
  });
  afterEach(() => void setSignoffBridge(restore));

  it("reads the latest run on open and shows it", async () => {
    render(<SignoffView />);
    expect(await screen.findByRole("heading", { name: "Not ready" })).toBeTruthy();
  });

  it("passes the typed run directory and PDK to the bridge", async () => {
    const collect = vi.fn(async () => load("report_fail.json"));
    setSignoffBridge({ collect });
    setInputs({ runDir: " /runs/flow/x ", pdk: "sky130" });
    await loadSignoff();
    expect(collect).toHaveBeenCalledWith({ root: null, runDir: "/runs/flow/x", pdk: "sky130" });
  });

  it("shows the error the backend returns", async () => {
    setSignoffBridge({ collect: async () => Promise.reject(new Error("there is no flow run yet")) });
    render(<SignoffView />);
    expect(await screen.findByText(/there is no flow run yet/)).toBeTruthy();
  });
});
