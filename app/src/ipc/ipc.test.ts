// Parses the JSON that the Rust serialisers wrote (app/src-tauri/src/ipc_tests.rs checks
// the same files against the Rust types). If this fails after a core change, regenerate
// the fixtures (`UPDATE_FIXTURES=1 cargo test -p indie-app ipc_fixtures`) and update
// types.ts and parse.ts together.

import { describe, expect, it } from "vitest";

import {
  ShapeError,
  parseCoreEvent,
  parseDiagnostic,
  parseDockRuns,
  parseDoctorReport,
  parseProjectInfo,
  parseProjectStatus,
  parseProjectSummary,
  parseRecentProjects,
  parseRunEventPayload,
  parseRunFinishedPayload,
  parseRunLog,
  parseRunRecord,
  parseTemplates,
  parseTree,
} from "./index.ts";

const modules = import.meta.glob("./fixtures/*.json", { eager: true, import: "default" });

function fixture(name: string): unknown {
  const value = modules[`./fixtures/${name}`];
  if (value === undefined) throw new Error(`missing fixture ${name}`);
  return value;
}

describe("Rust fixtures parse into the TS types", () => {
  it("RunRecord (passing sim)", () => {
    const r = parseRunRecord(fixture("run_record_sim.json"));
    expect(r.op).toBe("sim");
    expect(r.ok).toBe(true);
    expect(r.commands).toHaveLength(2);
    expect(r.commands[0]?.exit_code).toBe(0);
    expect(r.metrics["verdict"]).toBe("pass");
    expect(r.diagnostics).toEqual([]);
  });

  it("RunRecord (failed, cancelled, with diagnostics of every optional shape)", () => {
    const r = parseRunRecord(fixture("run_record_lint.json"));
    expect(r.ok).toBe(false);
    expect(r.commands[0]?.exit_code).toBeNull();
    expect(r.commands[0]?.cancelled).toBe(true);
    const [full, coded, bare] = r.diagnostics;
    expect(full).toMatchObject({ severity: "error", file: "C:/proj/rtl/counter.v", line: 12, column: 5 });
    expect(coded).toMatchObject({ severity: "warning", code: "UNUSED", line: 3 });
    expect(coded?.column).toBeUndefined();
    expect(bare).toEqual({ severity: "note", tool: "iverilog", message: "no source location" });
  });

  it("Event variants", () => {
    const events = (fixture("events.json") as unknown[]).map((e) => parseCoreEvent(e));
    expect(events.map((e) => e.event)).toEqual(["run_started", "command", "line", "line"]);
    expect(events[2]).toMatchObject({ stream: "stdout", text: "count = 5" });
    expect(events[3]).toMatchObject({ stream: "stderr" });
  });

  it("run event and run finished payloads", () => {
    expect(parseRunEventPayload(fixture("run_event_payload.json")).run_id).toBe("run-1");
    const ok = parseRunFinishedPayload(fixture("run_finished_ok.json"));
    expect(ok.record?.op).toBe("sim");
    expect(ok.error).toBeUndefined();
    const failed = parseRunFinishedPayload(fixture("run_finished_error.json"));
    expect(failed.record).toBeUndefined();
    expect(failed.error).toContain("no RTL files");
  });

  it("DoctorReport", () => {
    const d = parseDoctorReport(fixture("doctor_report.json"));
    expect(d.backends.map((b) => b.label)).toEqual(["native", "wsl:Ubuntu"]);
    expect(d.tools[0]).toMatchObject({ name: "iverilog", stage: "simulation", found: true });
    expect(d.tools[1]).toEqual(expect.objectContaining({ name: "yosys", found: false }));
    expect(d.tools[1]?.version).toBeUndefined();
  });

  it("ProjectInfo, templates and the file tree", () => {
    expect(parseProjectInfo(fixture("project_info.json")).top).toBe("counter");
    expect(parseTemplates(fixture("templates.json"))[0]?.name).toBe("counter");
    const tree = parseTree(fixture("tree.json"));
    expect(tree[0]?.children?.[0]?.name).toBe("counter.v");
    expect(tree[1]?.children).toBeUndefined();
  });
});

describe("drift is caught with a precise message", () => {
  it("rejects an unknown severity", () => {
    expect(() => parseDiagnostic({ severity: "fatal", tool: "x", message: "m" })).toThrow(/Diagnostic\.severity/);
  });

  it("rejects a missing field and names its path", () => {
    const record = structuredClone(fixture("run_record_sim.json")) as Record<string, unknown>;
    delete record["summary"];
    expect(() => parseRunRecord(record)).toThrow(/RunRecord\.summary: expected string/);
  });

  it("rejects a wrong type deep inside the record", () => {
    const record = structuredClone(fixture("run_record_lint.json")) as { diagnostics: { line: unknown }[] };
    record.diagnostics[0]!.line = "12";
    expect(() => parseRunRecord(record)).toThrow(/RunRecord\.diagnostics\[0\]\.line/);
  });

  it("rejects an unknown event tag", () => {
    expect(() => parseCoreEvent({ event: "progress" })).toThrow(ShapeError);
  });

  it("rejects a finished payload with both or neither of record and error", () => {
    expect(() => parseRunFinishedPayload({ run_id: "r" })).toThrow(/exactly one/);
    const both = { ...(fixture("run_finished_ok.json") as object), error: "x" };
    expect(() => parseRunFinishedPayload(both)).toThrow(/exactly one/);
  });

  it("ProjectStatus: empty, mixed and Learning-PDK projects", () => {
    const empty = parseProjectStatus(fixture("project_status_empty.json"));
    expect(empty.stages.map((s) => s.state)).toEqual(["not_run", "not_run", "not_run", "not_run", "not_run"]);
    expect(empty.pdk_class).toBeNull();
    expect(empty.stages[0]?.checks[0]?.run).toBeNull();

    const mixed = parseProjectStatus(fixture("project_status_mixed.json"));
    expect(mixed.stages.map((s) => s.state)).toEqual(["warn", "warn", "ok", "fail", "not_run"]);
    expect(mixed.stages[1]?.checks[0]).toMatchObject({ id: "lint", state: "warn", run: "lint/20261126-100000" });

    const learning = parseProjectStatus(fixture("project_status_learning.json"));
    expect(learning.pdk_class).toBe("learning");
    expect(learning.learning_note).toBe("Predictive PDK, not manufacturable");
    expect(learning.stages.every((s) => s.state === "ok")).toBe(true);
    expect(JSON.stringify(learning).toLowerCase()).not.toMatch(/tapeout|manufacturing/);
  });

  it("rejects a status with the stages out of order or an unknown state", () => {
    const good = fixture("project_status_empty.json") as { stages: unknown[] };
    expect(() => parseProjectStatus({ ...good, stages: [...good.stages].reverse() })).toThrow(ShapeError);
    const bad = { ...good, stages: good.stages.map((s) => ({ ...(s as object), state: "green" })) };
    expect(() => parseProjectStatus(bad)).toThrow(ShapeError);
  });

  it("ProjectSummary: new, mixed and Learning-PDK projects (missing values are null)", () => {
    const empty = parseProjectSummary(fixture("project_summary_empty.json"));
    expect([empty.pdk, empty.constraints, empty.last_run, empty.synth, empty.sta]).toEqual([null, null, null, null, null]);
    const mixed = parseProjectSummary(fixture("project_summary_mixed.json"));
    expect(mixed.synth).toMatchObject({ cells: 1204, area_um2: null });
    expect(mixed.sta?.fmax_mhz).toBe(96.2);
    expect(mixed.last_run?.ok).toBe(false);
    const learning = parseProjectSummary(fixture("project_summary_learning.json"));
    expect(learning.pdk_class).toBe("learning");
    expect(JSON.stringify(learning).toLowerCase()).not.toMatch(/tapeout|manufacturing|ready for fab/);
  });

  it("RecentProject[]: rows with and without a readable project", () => {
    const rows = parseRecentProjects(fixture("recent_projects.json"));
    expect(rows.map((r) => r.name)).toEqual(["uart_tx", "counter", "blink", "old"]);
    expect(rows[3]?.summary).toBeNull();
    expect(() => parseRecentProjects([{ path: "x" }])).toThrow(ShapeError);
    expect(() => parseProjectSummary({ ...(fixture("project_summary_empty.json") as object), pdk_class: "gold" })).toThrow(ShapeError);
  });

  it("DockRun[] and RunLog: rows of every status, and a capped log", () => {
    const rows = parseDockRuns(fixture("runs_list.json"));
    expect(rows.map((r) => [r.number, r.op, r.status])).toEqual([
      [5, "synth", "incomplete"],
      [4, "flow", "cancelled"],
      [3, "lint", "failed"],
      [2, "sim", "ok"],
      [1, "sim", "corrupt"],
    ]);
    expect(rows[2]).toMatchObject({ id: "lint/20261126-100200", name: "20261126-100200", errors: 1, duration_ms: 420, design: "uart_tx" });
    expect(rows[0]?.duration_ms).toBeNull();
    const log = parseRunLog(fixture("run_log.json"));
    expect(log).toMatchObject({ truncated: true, total_bytes: 9_000_000 });
    expect(() => parseDockRuns([{ ...rows[0], status: "running" }])).toThrow(ShapeError);
    expect(() => parseRunLog({ text: "x" })).toThrow(ShapeError);
  });
});
