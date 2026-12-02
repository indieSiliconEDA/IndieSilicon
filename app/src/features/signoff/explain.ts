// The question "Explain" sends to the agent panel (2C) for one check. The wording contains
// "why" / "fail", which makes the backend attach the latest run results as project context.

import { runIdOf } from "../agent/explain.ts";
import { checkLabel } from "./model.ts";
import { KIND_LABEL } from "./types.ts";
import type { Check, SignoffReport } from "./types.ts";

const MAX_DETAILS = 1500;

export function explainCheckMessage(report: SignoffReport, check: Check): string {
  const name = checkLabel(check, KIND_LABEL[check.kind]);
  const state = check.status === "fail" ? "fail" : check.status === "not_run" ? "not run" : "pass";
  const question = check.status === "pass" ? `What does the ${name} signoff result mean?` : `Why does the ${name} signoff check ${state}, and how do I fix it?`;
  const lines = [question, "", `Flow run id ${runIdOf({ run_dir: report.run_dir })} on PDK ${report.pdk} (${report.pdk_class}).`, `Result: ${state}. ${check.summary}`];
  if (check.source_reports.length > 0) lines.push("", `Reports: ${check.source_reports.join(", ")}`);
  if (check.details !== null && check.details !== undefined) {
    const json = JSON.stringify(check.details);
    lines.push("", `Details${json.length > MAX_DETAILS ? " (cut)" : ""}: ${json.slice(0, MAX_DETAILS)}`);
  }
  return lines.join("\n");
}
