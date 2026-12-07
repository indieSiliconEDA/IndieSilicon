// The Test Explorer against a fake bridge: parsing of what Rust sends (fixtures written by the
// Rust tests), the pure model, the run flow with streamed events, and the tree component.
// Nothing here starts a tool; the real cocotb run is the ignored Rust test in `tests.rs`.

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { tabsStore } from "../../core/tabs.ts";
import { ShapeError, setApi } from "../../ipc/index.ts";
import type { IndieApi, RunRecord } from "../../ipc/index.ts";
import { resetEditorState, revealStore } from "../editor/api.ts";
import { projectStore } from "../project/api.ts";
import { runsStore } from "../runs/api.ts";
import {
  cancelTests,
  handleTestsEvent,
  isBusy,
  onTestsFinished,
  refreshTests,
  resetTestsState,
  runFailedTests,
  runSimEntry,
  runTests,
  runWithWaveform,
  startTests,
  testsStore,
  waveformFor,
} from "./api.ts";
import { setTestsBridge } from "./bridge.ts";
import type { TestsBridge, TestsEventPayload } from "./bridge.ts";
import { TestsStatus } from "./StatusItem.tsx";
import {
  SIM_ID,
  applyCocotbRecord,
  applyLine,
  applySimRecord,
  buildEntries,
  failedIds,
  formatDuration,
  markQueued,
  summarize,
} from "./model.ts";
import { parseListing, parseResults } from "./parse.ts";
import { TestsView } from "./TestsView.tsx";
import type { TestResult, TestsListing } from "./types.ts";

const fixtures = import.meta.glob("./fixtures/*.json", { eager: true, import: "default" });
const fixture = (name: string) => fixtures[`./fixtures/${name}`] as Record<string, unknown>;

const ROOT = "/proj";
const TEST_FILE = `${ROOT}/tests/test_counter.py`;

const cocotbListing = (): TestsListing => parseListing(fixture("listing.json"));
const plainListing = (): TestsListing => parseListing(fixture("listing_plain.json"));
const bothListing = (): TestsListing => ({ ...cocotbListing(), sim: plainListing().sim });

const result = (name: string, over: Partial<TestResult> = {}): TestResult => ({ module: "test_counter", name, status: "pass", duration_s: 0.01, ...over });

function record(op: string, results: TestResult[] | null, over: Partial<RunRecord> = {}): RunRecord {
  const failed = (results ?? []).some((r) => r.status === "fail" || r.status === "error");
  return {
    op,
    ok: !failed,
    summary: failed ? "FAIL: 1 of 3 test(s) failed" : "PASS: 3 passed",
    run_dir: `${ROOT}/runs/${op}/20261127-100000`,
    started: "2026-11-27T10:00:00+00:00",
    duration_ms: 1200,
    commands: [],
    diagnostics: [],
    metrics: results ? { tests: results } : {},
    artifacts: [],
    ...over,
  };
}

const ALL_PASS = [result("reset_clears_count"), result("counts_up_when_enabled"), result("holds_when_disabled")];
const ONE_FAIL = [
  result("reset_clears_count"),
  result("counts_up_when_enabled", { status: "fail", message: "count 3 != 2", traceback: "Traceback...", file: TEST_FILE, line: 30, seed: 7 }),
  result("holds_when_disabled"),
];

// ---- fake bridge ------------------------------------------------------------------------

interface Fake extends TestsBridge {
  emit(line: string, runId?: string): void;
  finish(rec: RunRecord): void;
  fail(message: string): void;
  lastRunId(): string;
}

function fakeBridge(listing: TestsListing = cocotbListing()): Fake {
  const listeners: Array<(p: TestsEventPayload) => void> = [];
  let pending: { res: (r: RunRecord) => void; rej: (e: Error) => void } | null = null;
  let runId = "";
  const start = (id: string) =>
    new Promise<RunRecord>((res, rej) => {
      runId = id;
      pending = { res, rej };
    });
  const f: Fake = {
    list: vi.fn(() => Promise.resolve(listing)),
    run: vi.fn((a: { runId: string }) => start(a.runId)),
    runSim: vi.fn((a: { runId: string }) => start(a.runId)),
    cancel: vi.fn(() => Promise.resolve(true)),
    coverage: vi.fn(() => Promise.resolve(null)),
    onEvent: vi.fn((cb: (p: TestsEventPayload) => void) => {
      listeners.push(cb);
      return Promise.resolve(() => undefined);
    }),
    emit: (text, id) => listeners.forEach((l) => l({ run_id: id ?? runId, event: { event: "line", stream: "stdout", text } })),
    finish: (rec) => pending?.res(rec),
    fail: (m) => pending?.rej(new Error(m)),
    lastRunId: () => runId,
  };
  return f;
}

function fakeApi(): IndieApi {
  const unlisten = () => Promise.resolve(() => undefined);
  return {
    openProject: vi.fn(),
    newProject: vi.fn(),
    listTemplates: vi.fn(),
    projectTree: vi.fn(() => Promise.resolve([])),
    readFile: vi.fn(() => Promise.resolve("import cocotb\n")),
    writeFile: vi.fn(() => Promise.resolve()),
    createEntry: vi.fn(() => Promise.resolve()),
    renameEntry: vi.fn(() => Promise.resolve()),
    deleteEntry: vi.fn(() => Promise.resolve()),
    setTopModule: vi.fn(() => Promise.reject(new Error("not in this test"))),
    missingTops: vi.fn(() => Promise.resolve([])),
    runOp: vi.fn(),
    cancelOp: vi.fn(() => Promise.resolve(true)),
    doctor: vi.fn(),
    recentProjects: vi.fn(),
    recentAdd: vi.fn(),
    recentRemove: vi.fn(),
    projectSummary: vi.fn(),
    onRunEvent: vi.fn(unlisten),
    onRunFinished: vi.fn(unlisten),
    pickDirectory: vi.fn(),
  } as IndieApi;
}

let bridge: Fake;
let restoreBridge: TestsBridge;

async function setup(listing: TestsListing = cocotbListing()): Promise<Fake> {
  bridge = fakeBridge(listing);
  restoreBridge = setTestsBridge(bridge);
  // What startTests does for the event stream; the project wiring has its own test.
  await bridge.onEvent(handleTestsEvent);
  await refreshTests();
  return bridge;
}

beforeEach(() => {
  setApi(fakeApi());
  projectStore.set({ info: { name: "counter", root: ROOT, top: "counter", backends: [] }, tree: [], loading: false, error: null });
  runsStore.set({ current: null, lines: [], dropped: 0, latest: {}, last: null });
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
  resetEditorState();
  resetTestsState();
});

afterEach(() => {
  cleanup();
  setTestsBridge(restoreBridge ?? fakeBridge());
  projectStore.set({ info: null, tree: [], loading: false, error: null });
});

// ---- parsing ----------------------------------------------------------------------------

describe("parsing what Rust sends", () => {
  it("reads the listing of the counter_cocotb template with file and line of each test", () => {
    const l = cocotbListing();
    expect(l.cocotb?.tests.map((t) => t.name)).toEqual(["reset_clears_count", "counts_up_when_enabled", "holds_when_disabled"]);
    expect(l.cocotb?.tests[0]).toMatchObject({ module: "test_counter", file: TEST_FILE, skip: false, parametrized: false });
    expect(l.cocotb?.tests[0]?.line).toBeGreaterThan(0);
    expect(l.sim).toBeNull();
  });

  it("reads a plain project: no cocotb, a note, and the testbench as one entry", () => {
    const l = plainListing();
    expect(l.cocotb).toBeNull();
    expect(l.cocotb_note).toContain("[test]");
    expect(l.sim).toMatchObject({ top: "tb_counter", simulator: "icarus" });
  });

  it("reads the results of a real cocotb run (metrics.tests of a failing run)", () => {
    const results = parseResults(fixture("metrics_mixed.json"));
    expect(results).toHaveLength(9);
    const failed = results.filter((r) => r.status === "fail");
    expect(failed).toHaveLength(3);
    expect(failed[0]).toMatchObject({ module: "test_counter", name: "reset_and_count", line: 15, seed: 1795698642 });
    expect(results.some((r) => r.status === "skip")).toBe(true);
  });

  it("fails loudly, naming the field, when the shape drifts", () => {
    const broken = JSON.parse(JSON.stringify(fixture("listing.json"))) as { cocotb: { tests: Array<Record<string, unknown>> } };
    delete broken.cocotb.tests[1]!["line"];
    expect(() => parseListing(broken)).toThrow(ShapeError);
    expect(() => parseListing(broken)).toThrow(/TestsListing\.cocotb\.tests\[1\]\.line/);
    expect(() => parseResults({ tests: [{ module: "m", name: "n", status: "maybe", duration_s: 0 }] })).toThrow(/status/);
  });
});

// ---- model ------------------------------------------------------------------------------

describe("model", () => {
  const entries = () => buildEntries(bothListing());

  it("builds one entry per cocotb test plus the plain testbench", () => {
    const e = entries();
    expect(e.map((x) => x.id)).toEqual(["test_counter.reset_clears_count", "test_counter.counts_up_when_enabled", "test_counter.holds_when_disabled", SIM_ID]);
    expect(e.at(-1)).toMatchObject({ kind: "sim", name: "tb_counter", phase: "idle" });
    expect(e[0]).toMatchObject({ file: TEST_FILE, phase: "idle" });
  });

  it("keeps the last result across a refresh, but not for tests that are gone", () => {
    const done = applyCocotbRecord(entries(), record("test", ONE_FAIL));
    const refreshed = buildEntries(parseListing({ ...fixture("listing.json"), cocotb: { modules: [], tests: cocotbListing().cocotb!.tests.slice(0, 2) } }), done);
    expect(refreshed.map((e) => e.phase)).toEqual(["pass", "fail"]);
    expect(refreshed[1]?.message).toBe("count 3 != 2");
  });

  it("follows cocotb's log live: running, then passed or failed", () => {
    let e = markQueued(entries(), null);
    expect(e.filter((x) => x.phase === "queued")).toHaveLength(3);
    e = applyLine(e, "     0.00ns INFO     cocotb.regression                  running test_counter.reset_clears_count (1/3)");
    expect(e[0]?.phase).toBe("running");
    e = applyLine(e, "    15.00ns INFO     cocotb.regression                  test_counter.reset_clears_count passed");
    e = applyLine(e, "    15.00ns INFO     cocotb.regression                  running test_counter.counts_up_when_enabled (2/3)");
    e = applyLine(e, "    75.00ns INFO     cocotb.regression                  test_counter.counts_up_when_enabled failed");
    expect(e.map((x) => x.phase).slice(0, 3)).toEqual(["pass", "fail", "queued"]);
    // The summary table cocotb prints at the end is not a status line.
    const same = applyLine(e, "** test_counter.holds_when_disabled   PASS   15.00   0.00 **");
    expect(same).toBe(e);
  });

  it("applies the final record: results win over the live guesses, with file:line of the failure", () => {
    let e = markQueued(entries(), null);
    e = applyLine(e, "cocotb.regression running test_counter.reset_clears_count (1/3)");
    e = applyCocotbRecord(e, record("test", ONE_FAIL));
    const failed = e.find((x) => x.phase === "fail")!;
    expect(failed).toMatchObject({ id: "test_counter.counts_up_when_enabled", failFile: TEST_FILE, failLine: 30, message: "count 3 != 2", seed: 7, durationMs: 10 });
    expect(e.filter((x) => x.phase === "pass")).toHaveLength(2);
    expect(summarize(e)).toMatchObject({ passed: 2, failed: 1 });
    expect(failedIds(e)).toEqual(["test_counter.counts_up_when_enabled"]);
  });

  it("sends queued tests with no result back to idle (build failure, cancelled run)", () => {
    const queued = markQueued(entries(), null);
    const after = applyCocotbRecord(queued, record("test", [], { ok: false, summary: "build failed (1 problem(s))" }));
    expect(after.filter((x) => x.kind === "cocotb").map((x) => x.phase)).toEqual(["idle", "idle", "idle"]);
  });

  it("folds the variants of a parametrized test into one entry, worst result first", () => {
    const listing = parseListing({
      ...fixture("listing.json"),
      cocotb: { modules: [TEST_FILE], tests: [{ ...cocotbListing().cocotb!.tests[0], name: "width", parametrized: true }] },
    });
    const e = applyCocotbRecord(
      buildEntries(listing),
      record("test", [result("width/n=1", { duration_s: 0.5 }), result("width/n=2", { status: "fail", message: "boom", line: 9, file: TEST_FILE, duration_s: 0.25 })]),
    );
    expect(e).toHaveLength(1);
    expect(e[0]).toMatchObject({ phase: "fail", durationMs: 750, message: "boom", failLine: 9 });
  });

  it("shows tests that discovery could not see, marked as such", () => {
    const e = applyCocotbRecord(buildEntries(cocotbListing()), record("test", [...ALL_PASS, result("generated_0", { module: "test_extra" })]));
    expect(e.find((x) => x.id === "test_extra.generated_0")).toMatchObject({ dynamic: true, phase: "pass" });
  });

  it("maps the plain testbench run to its entry, pointing at the first located error", () => {
    const fail = record("sim", null, {
      ok: false,
      summary: "FAIL (1 problem(s))",
      diagnostics: [{ severity: "error", tool: "vvp", file: `${ROOT}/tb/tb_counter.v`, line: 21, message: "count mismatch" }],
    });
    const e = applySimRecord(entries(), fail).find((x) => x.id === SIM_ID)!;
    expect(e).toMatchObject({ phase: "fail", message: "count mismatch", failFile: `${ROOT}/tb/tb_counter.v`, failLine: 21 });
    const pass = applySimRecord(entries(), record("sim", null, { duration_ms: 340 })).find((x) => x.id === SIM_ID)!;
    expect(pass).toMatchObject({ phase: "pass", durationMs: 340 });
    const cancelled = applySimRecord(entries(), record("sim", null, { ok: false, commands: [{ tool: "vvp", backend: "native", argv: [], exit_code: null, duration_ms: 1, timed_out: false, cancelled: true }] }));
    expect(cancelled.find((x) => x.id === SIM_ID)?.phase).toBe("idle");
  });

  it("formats durations", () => {
    expect(formatDuration(undefined)).toBe("");
    expect(formatDuration(0.2)).toBe("<1 ms");
    expect(formatDuration(340)).toBe("340 ms");
    expect(formatDuration(1234)).toBe("1.23 s");
    expect(formatDuration(12345)).toBe("12.3 s");
  });
});

// ---- run flow ---------------------------------------------------------------------------

describe("running tests", () => {
  it("lists the tests of the open project", async () => {
    await setup();
    expect(bridge.list).toHaveBeenCalledWith(ROOT);
    expect(testsStore.get().entries).toHaveLength(3);
  });

  it("run all: queues every test, follows the stream, and ends with the results and the Problems record", async () => {
    await setup();
    const finished = vi.fn();
    onTestsFinished(finished);
    const run = runTests();
    await waitFor(() => expect(bridge.run).toHaveBeenCalled());
    expect(bridge.run).toHaveBeenCalledWith({ root: ROOT, names: [], waves: false, runId: expect.any(String) });
    expect(testsStore.get().entries.every((e) => e.phase === "queued")).toBe(true);
    expect(isBusy()).toBe(true);

    act(() => {
      handleTestsEvent({ run_id: bridge.lastRunId(), event: { event: "command", tool: "python", backend: "native", argv: ["C:/py/python.exe", "-u", "run_cocotb.py"] } });
      bridge.emit("cocotb.regression running test_counter.reset_clears_count (1/3)");
    });
    expect(testsStore.get().entries[0]?.phase).toBe("running");
    expect(testsStore.get().output.join("\n")).toContain("$ [native] python -u run_cocotb.py");
    // Another run's lines are ignored.
    act(() => bridge.emit("cocotb.regression running test_counter.holds_when_disabled (3/3)", "someone-else"));
    expect(testsStore.get().entries[2]?.phase).toBe("queued");

    const rec = record("test", ONE_FAIL, { artifacts: [`${ROOT}/runs/test/1/results.xml`] });
    await act(async () => {
      bridge.finish(rec);
      await run;
    });
    expect(testsStore.get().run).toBeNull();
    expect(testsStore.get().entries.map((e) => e.phase)).toEqual(["pass", "fail", "pass"]);
    expect(testsStore.get().seed).toBe(7);
    // The rest of the app finds the record where it looks for it.
    expect(runsStore.get().latest["test"]).toBe(rec);
    expect(runsStore.get().last?.op).toBe("test");
    expect(finished).toHaveBeenCalledWith(rec);
    expect(isBusy()).toBe(false);
  });

  it("runs one test, or only the failed ones", async () => {
    await setup();
    let p = runTests({ names: ["test_counter.counts_up_when_enabled"] });
    await waitFor(() => expect(bridge.run).toHaveBeenCalledTimes(1));
    expect(bridge.run).toHaveBeenLastCalledWith(expect.objectContaining({ names: ["test_counter.counts_up_when_enabled"] }));
    expect(testsStore.get().entries.map((e) => e.phase)).toEqual(["idle", "queued", "idle"]);
    await act(async () => {
      bridge.finish(record("test", ONE_FAIL));
      await p;
    });

    p = runFailedTests() as Promise<RunRecord | null>;
    await waitFor(() => expect(bridge.run).toHaveBeenCalledTimes(2));
    expect(bridge.run).toHaveBeenLastCalledWith(expect.objectContaining({ names: ["test_counter.counts_up_when_enabled"] }));
    await act(async () => {
      bridge.finish(record("test", ALL_PASS));
      await p;
    });
    expect(testsStore.get().entries.map((e) => e.phase)).toEqual(["pass", "pass", "pass"]);
    // Nothing failed any more: nothing to rerun.
    expect(await runFailedTests()).toBeNull();
    expect(bridge.run).toHaveBeenCalledTimes(2);
  });

  it("does not start a second run while one is going", async () => {
    await setup();
    const first = runTests();
    await waitFor(() => expect(bridge.run).toHaveBeenCalled());
    expect(await runTests()).toBeNull();
    expect(await runSimEntry()).toBeNull();
    await act(async () => {
      bridge.finish(record("test", ALL_PASS));
      await first;
    });
    expect(bridge.run).toHaveBeenCalledTimes(1);
  });

  it("does not start while the toolbar is running something", async () => {
    await setup();
    runsStore.set((s) => ({ ...s, current: { runId: "r1", op: "sim", cancelling: false } }));
    expect(await runTests()).toBeNull();
    expect(bridge.run).not.toHaveBeenCalled();
  });

  it("cancels by run id", async () => {
    await setup();
    const p = runTests();
    await waitFor(() => expect(bridge.run).toHaveBeenCalled());
    await act(async () => {
      await cancelTests();
    });
    expect(bridge.cancel).toHaveBeenCalledWith(bridge.lastRunId());
    expect(testsStore.get().run?.cancelling).toBe(true);
    await act(async () => {
      bridge.finish(record("test", [], { ok: false, summary: "cancelled", commands: [{ tool: "python", backend: "native", argv: [], exit_code: null, duration_ms: 1, timed_out: false, cancelled: true }] }));
      await p;
    });
    expect(testsStore.get().entries.every((e) => e.phase === "idle")).toBe(true);
    expect(testsStore.get().banner).toBeNull();
  });

  it("explains a run that could not build instead of showing red tests", async () => {
    await setup();
    const p = runTests();
    await waitFor(() => expect(bridge.run).toHaveBeenCalled());
    await act(async () => {
      bridge.finish(record("test", [], { ok: false, summary: "build failed (1 problem(s))", diagnostics: [{ severity: "error", tool: "iverilog", file: `${ROOT}/rtl/counter.v`, line: 3, message: "syntax error" }] }));
      await p;
    });
    expect(testsStore.get().banner).toBe("build failed (1 problem(s)): syntax error");
    expect(testsStore.get().entries.every((e) => e.phase === "idle")).toBe(true);
  });

  it("shows the reason when the run cannot start at all (no cocotb, no Python)", async () => {
    await setup();
    const p = runTests();
    await waitFor(() => expect(bridge.run).toHaveBeenCalled());
    await act(async () => {
      bridge.fail("Python not found. Install Python 3.9+ with cocotb");
      await p;
    });
    expect(testsStore.get().banner).toContain("Python not found");
    expect(testsStore.get().run).toBeNull();
    expect(testsStore.get().entries.every((e) => e.phase === "idle")).toBe(true);
  });

  it("runs the plain testbench as one entry and records it like the toolbar's Sim", async () => {
    await setup(plainListing());
    expect(testsStore.get().entries.map((e) => e.id)).toEqual([SIM_ID]);
    const p = runSimEntry({ coverage: true });
    await waitFor(() => expect(bridge.runSim).toHaveBeenCalledWith({ root: ROOT, coverage: true, runId: expect.any(String) }));
    expect(testsStore.get().entries[0]?.phase).toBe("running");
    const rec = record("sim", null, { duration_ms: 90 });
    await act(async () => {
      bridge.finish(rec);
      await p;
    });
    expect(testsStore.get().entries[0]).toMatchObject({ phase: "pass", durationMs: 90 });
    expect(runsStore.get().latest["sim"]).toBe(rec);
  });

  it("the toolbar's Sim button updates the testbench entry too", async () => {
    await setup(plainListing());
    const off = startTests();
    const { handleRunFinished } = await import("../runs/api.ts");
    runsStore.set((s) => ({ ...s, current: { runId: "r9", op: "sim", cancelling: false } }));
    handleRunFinished({ run_id: "r9", record: record("sim", null, { ok: false, summary: "FAIL (1 problem(s))", diagnostics: [{ severity: "error", tool: "vvp", message: "mismatch" }] }) });
    expect(testsStore.get().entries[0]).toMatchObject({ phase: "fail", message: "mismatch" });
    off();
  });

  it("start-up wiring: subscribes to events and re-lists when the project changes", async () => {
    await setup();
    const off = startTests();
    await waitFor(() => expect(bridge.onEvent).toHaveBeenCalled());
    projectStore.set((s) => ({ ...s, info: { name: "other", root: "/other", top: "x", backends: [] } }));
    await waitFor(() => expect(bridge.list).toHaveBeenLastCalledWith("/other"));
    off();
  });

  it("a listing error (broken indie.toml) is kept as the error, with no tests", async () => {
    bridge = fakeBridge();
    restoreBridge = setTestsBridge(bridge);
    (bridge.list as ReturnType<typeof vi.fn>).mockRejectedValueOnce(new Error("invalid indie.toml: unknown field `tset`"));
    await refreshTests();
    expect(testsStore.get().listError).toContain("unknown field");
    expect(testsStore.get().entries).toEqual([]);
  });
});

// ---- waveform integration ---------------------------------------------------------------

describe("waveforms", () => {
  const WAVE = `${ROOT}/runs/test/20261127-100000/sim_build/counter.fst`;

  it("keeps the waveform of a run that dumped one, for the tests that run covered", async () => {
    await setup();
    const p = runTests({ names: ["test_counter.counts_up_when_enabled"], waves: true });
    await waitFor(() => expect(bridge.run).toHaveBeenCalledWith(expect.objectContaining({ waves: true })));
    await act(async () => {
      bridge.finish(record("test", ONE_FAIL, { artifacts: [WAVE] }));
      await p;
    });
    const [a, b] = testsStore.get().entries;
    expect(waveformFor(testsStore.get().entries[1]!)).toEqual({ path: WAVE });
    // It was a run of one test: it says nothing about the others.
    expect(waveformFor(a!)).toBeNull();
    expect(waveformFor(b!)).not.toBeNull();
  });

  it("Run with waveform reruns that one test with waves on and opens the viewer tab", async () => {
    await setup();
    const entry = testsStore.get().entries[1]!;
    const p = runWithWaveform(entry);
    await waitFor(() => expect(bridge.run).toHaveBeenCalledWith({ root: ROOT, names: [entry.id], waves: true, runId: expect.any(String) }));
    await act(async () => {
      bridge.finish(record("test", ONE_FAIL, { artifacts: [WAVE] }));
      await p;
    });
    const tab = tabsStore.get().tabs.find((t) => t.kind === "waveform");
    expect(tab?.params?.["path"]).toBe(WAVE);
  });

  it("the Waveform checkbox applies to every run", async () => {
    await setup();
    const { setWaves } = await import("./api.ts");
    setWaves(true);
    const p = runTests();
    await waitFor(() => expect(bridge.run).toHaveBeenCalledWith(expect.objectContaining({ waves: true })));
    await act(async () => {
      bridge.finish(record("test", ALL_PASS));
      await p;
    });
    setWaves(false);
  });
});

// ---- the tree ---------------------------------------------------------------------------

describe("TestsView", () => {
  async function renderView(listing: TestsListing = cocotbListing()) {
    await setup(listing);
    render(<TestsView />);
    await screen.findByText("reset_clears_count");
  }

  async function finishRun(rec: RunRecord, p: Promise<unknown>) {
    await act(async () => {
      bridge.finish(rec);
      await p;
    });
  }

  it("lists the tests under their module, with run buttons", async () => {
    await renderView();
    const group = screen.getByRole("group", { name: "test_counter" });
    expect(within(group).getByText("counts_up_when_enabled")).toBeTruthy();
    expect(within(group).getAllByRole("img", { name: "not run" })).toHaveLength(3);
    expect((screen.getByRole("button", { name: "Run failed tests" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("Run all calls the backend with no names and shows live statuses", async () => {
    await renderView();
    fireEvent.click(screen.getByRole("button", { name: "Run all tests" }));
    await waitFor(() => expect(bridge.run).toHaveBeenCalledWith(expect.objectContaining({ names: [] })));
    act(() => bridge.emit("cocotb.regression running test_counter.reset_clears_count (1/3)"));
    expect(screen.getAllByRole("img", { name: "running" })).toHaveLength(1);
    expect(screen.getAllByRole("img", { name: "waiting" })).toHaveLength(2);
    expect(screen.getByRole("button", { name: "Cancel the test run" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Refresh tests" }).hasAttribute("disabled")).toBe(true);
    await finishRun(record("test", ALL_PASS), Promise.resolve());
    await waitFor(() => expect(screen.getAllByRole("img", { name: "passed" })).toHaveLength(3));
    expect(screen.getByText("3 passed")).toBeTruthy();
    expect(screen.getAllByText("10 ms")).toHaveLength(3);
  });

  it("a failure shows its message and a link to file:line that opens the editor there", async () => {
    await renderView();
    fireEvent.click(screen.getByRole("button", { name: "Run all tests" }));
    await waitFor(() => expect(bridge.run).toHaveBeenCalled());
    await finishRun(record("test", ONE_FAIL), Promise.resolve());

    expect(await screen.findByText("count 3 != 2")).toBeTruthy();
    expect(screen.getByText("seed 7")).toBeTruthy();
    expect(screen.getByText("1 failed", { exact: false })).toBeTruthy();
    const link = screen.getByRole("button", { name: "tests/test_counter.py:30" });
    fireEvent.click(link);
    await waitFor(() => expect(revealStore.get()).toMatchObject({ line: 30 }));
    expect(tabsStore.get().tabs.some((t) => t.kind === "file" && String(t.params?.["path"]).endsWith("tests/test_counter.py"))).toBe(true);
    // The failure can be folded away again.
    fireEvent.click(screen.getByRole("button", { name: /^failed counts_up_when_enabled/ }));
    expect(screen.queryByText("count 3 != 2")).toBeNull();
  });

  it("Run failed reruns only the failed test", async () => {
    await renderView();
    const p = runTests();
    await waitFor(() => expect(bridge.run).toHaveBeenCalled());
    await finishRun(record("test", ONE_FAIL), p);
    await screen.findByText("count 3 != 2");
    fireEvent.click(screen.getByRole("button", { name: "Run failed tests" }));
    await waitFor(() => expect(bridge.run).toHaveBeenCalledTimes(2));
    expect(bridge.run).toHaveBeenLastCalledWith(expect.objectContaining({ names: ["test_counter.counts_up_when_enabled"] }));
  });

  it("offers Run with waveform for a failure, then Open waveform once there is one", async () => {
    await renderView();
    const p = runTests();
    await waitFor(() => expect(bridge.run).toHaveBeenCalled());
    await finishRun(record("test", ONE_FAIL), p);
    expect(screen.queryByRole("button", { name: "Open waveform" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Run with waveform" }));
    await waitFor(() => expect(bridge.run).toHaveBeenLastCalledWith(expect.objectContaining({ names: ["test_counter.counts_up_when_enabled"], waves: true })));
    const wave = `${ROOT}/runs/test/2/sim_build/counter.fst`;
    await finishRun(record("test", ONE_FAIL, { artifacts: [wave] }), Promise.resolve());
    // The viewer opened by itself...
    await waitFor(() => expect(tabsStore.get().tabs.some((t) => t.kind === "waveform")).toBe(true));
    // ...and the button reopens it later.
    tabsStore.set({ tabs: [], activeId: null, dirty: {} });
    fireEvent.click(await screen.findByRole("button", { name: "Open waveform" }));
    expect(tabsStore.get().tabs.find((t) => t.kind === "waveform")?.params?.["path"]).toBe(wave);
  });

  it("shows the plain testbench as one entry in a project without cocotb", async () => {
    await setup(plainListing());
    render(<TestsView />);
    const group = await screen.findByRole("group", { name: "Testbench ([sim])" });
    expect(within(group).getByText("Testbench tb_counter")).toBeTruthy();
    expect(screen.getByText(/cocotb tests are optional\. Add a \[test\] section/)).toBeTruthy();
    expect(screen.queryByText(/cocotb: No/)).toBeNull();
    fireEvent.click(within(group).getByRole("button", { name: "Run Testbench tb_counter" }));
    await waitFor(() => expect(bridge.runSim).toHaveBeenCalledWith(expect.objectContaining({ coverage: false })));
    await finishRun(record("sim", null, { ok: false, summary: "FAIL (1 problem(s))", diagnostics: [{ severity: "error", tool: "vvp", file: `${ROOT}/tb/tb_counter.v`, line: 21, message: "count mismatch" }] }), Promise.resolve());
    expect(await screen.findByText("count mismatch")).toBeTruthy();
    expect(screen.getByRole("button", { name: "tb/tb_counter.v:21" })).toBeTruthy();
  });

  it("says why there are no tests and how to get some", async () => {
    await setup({ cocotb: null, cocotb_note: "No [test] section in indie.toml (add `[test]` to use cocotb tests).", sim: null });
    render(<TestsView />);
    expect(await screen.findByText("No tests found.")).toBeTruthy();
    expect(screen.getByText(/No \[test\] section/)).toBeTruthy();
  });

  it("explains the Waveform check box with a visible hint", async () => {
    await setup(plainListing());
    render(<TestsView />);
    const box = await screen.findByRole("checkbox", { name: "Waveform" });
    expect(box.getAttribute("aria-describedby")).toBe("tests-waves-hint");
    expect(document.getElementById("tests-waves-hint")?.textContent).toMatch(/Save a waveform/);
  });

  it("asks for a project when none is open", () => {
    projectStore.set({ info: null, tree: [], loading: false, error: null });
    render(<TestsView />);
    expect(screen.getByText("Open a project to see its tests.")).toBeTruthy();
  });

  it("the status bar item summarises and opens the explorer", async () => {
    await setup();
    render(<TestsStatus />);
    expect(screen.queryByRole("button")).not.toBeNull();
    const p = runTests();
    await waitFor(() => expect(bridge.run).toHaveBeenCalled());
    expect(screen.getByText("tests running...")).toBeTruthy();
    await finishRun(record("test", ONE_FAIL), p);
    expect(await screen.findByText("tests 1 failed")).toBeTruthy();
  });
});
