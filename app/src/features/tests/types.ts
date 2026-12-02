// Types of the Test Explorer. They mirror what `app/src-tauri/src/tests.rs` sends (the listing)
// and what `indie-core`'s `Workspace::test` puts in `RunRecord.metrics.tests` (the results,
// `indie_tools::cocotb::TestResult`). Optional Rust fields are absent in JSON, not null.

/** One test found in the Python modules (`indie_tools::cocotb::DiscoveredTest`). */
export interface DiscoveredTest {
  module: string;
  name: string;
  /** Absolute host path of the Python file. */
  file: string;
  /** 1-based line of the first decorator. */
  line: number;
  skip: boolean;
  expect_fail: boolean;
  parametrized: boolean;
}

/** The `[sim]` testbench, shown as one entry. */
export interface SimEntryInfo {
  top: string;
  simulator: string;
  testbench: string[];
  coverage: boolean;
}

export interface TestsListing {
  cocotb: { modules: string[]; tests: DiscoveredTest[] } | null;
  /** Why there are no cocotb tests (no `[test]` section, no module matched, ...). */
  cocotb_note: string | null;
  sim: SimEntryInfo | null;
}

export type ResultStatus = "pass" | "fail" | "skip" | "error";

/** One entry of `metrics.tests` of a `test` run record. */
export interface TestResult {
  module: string;
  name: string;
  status: ResultStatus;
  duration_s: number;
  message?: string;
  traceback?: string;
  /** Where the failure happened (deepest frame outside cocotb), else the test itself. */
  file?: string;
  line?: number;
  sim_time?: number;
  seed?: number;
}

/** What the tree shows for an entry. `queued` is "selected for the run in progress". */
export type Phase = "idle" | "queued" | "running" | "pass" | "fail" | "error" | "skip";

export const FAILING: readonly Phase[] = ["fail", "error"];
