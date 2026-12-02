// Prefilled questions for "Explain this". They quote the diagnostic and name the run, so the
// model can call `read_run` for the details. The wording contains "why" / "fail", which makes
// the backend attach the latest run results as project context.

import { relativeTo } from "../../core/paths.ts";
import type { RunRecord } from "../../ipc/index.ts";
import type { Problem } from "../problems/api.ts";

/** The run id the agent's `read_run` tool takes: the run directory's name. */
export function runIdOf(record: Pick<RunRecord, "run_dir">): string {
  const parts = record.run_dir.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? record.run_dir;
}

function where(problem: Problem, root: string | null): string {
  if (!problem.file) return "(no file)";
  const file = root ? relativeTo(root, problem.file) : problem.file;
  const line = problem.line ? `:${problem.line}${problem.column ? `:${problem.column}` : ""}` : "";
  return `${file}${line}`;
}

export function explainProblemMessage(problem: Problem, record: RunRecord | undefined, root: string | null): string {
  const tool = `${problem.tool}${problem.code ? ` ${problem.code}` : ""}`;
  const run = record ? `, run id ${runIdOf(record)}` : "";
  return [
    `Why does this ${problem.severity} happen, and how do I fix it?`,
    "",
    `${where(problem, root)} [${tool}] ${problem.message}`,
    "",
    `It comes from the latest ${problem.op} run${run}.`,
  ].join("\n");
}

export function explainRunMessage(record: RunRecord): string {
  const lines = [
    `Why did the ${record.op} run fail?`,
    "",
    `Run id ${runIdOf(record)} (${record.op}): ${record.summary}`,
  ];
  const errors = record.diagnostics.filter((d) => d.severity === "error");
  if (errors.length > 0) lines.push("", `It reported ${errors.length} error${errors.length === 1 ? "" : "s"}.`);
  return lines.join("\n");
}
