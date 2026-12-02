// The dock's Messages tab (the old Problems panel): every diagnostic of the project, with severity filters and a
// find box, grouped by file. Clicking one opens the source location in the editor.

import { useMemo, useState } from "react";

import { showBottomPanel } from "../../core/layout.ts";
import { relativeTo } from "../../core/paths.ts";
import type { Severity } from "../../ipc/index.ts";
import { Button } from "../../ui/index.ts";
import { CircleX, Info, Search, TriangleAlert } from "../../ui/icons.ts";
import { useProjectRoot } from "../project/api.ts";
import { clearRecords } from "../runs/api.ts";
import { selectProblem } from "../workspaces/design-verify/selection.ts";
import { countBySeverity, openProblem, useProblems } from "./api.ts";
import type { Problem } from "./api.ts";
import "./messages.css";

const SEVERITIES: { id: Severity; label: string; Icon: typeof CircleX }[] = [
  { id: "error", label: "Errors", Icon: CircleX },
  { id: "warning", label: "Warnings", Icon: TriangleAlert },
  { id: "note", label: "Info", Icon: Info },
];

const matches = (p: Problem, q: string): boolean => !q || [p.message, p.file, p.tool, p.code, p.op].some((v) => v?.toLowerCase().includes(q));

export function ProblemsPanel() {
  const problems = useProblems();
  const root = useProjectRoot();
  const counts = countBySeverity(problems);
  const [shown, setShown] = useState<Record<Severity, boolean>>({ error: true, warning: true, note: true });
  const [query, setQuery] = useState("");
  const [grouped, setGrouped] = useState(true);

  const fileOf = (p: Problem) => (p.file ? (root ? relativeTo(root, p.file) : p.file) : "");

  const groups = useMemo(() => {
    const q = query.trim().toLowerCase();
    const visible = problems.filter((p) => shown[p.severity] && matches(p, q));
    if (!grouped) return { visible, groups: [{ file: null as string | null, items: visible }] };
    const byFile = new Map<string, Problem[]>();
    for (const p of visible) {
      const f = p.file ? (root ? relativeTo(root, p.file) : p.file) : "";
      byFile.set(f, [...(byFile.get(f) ?? []), p]);
    }
    // Files in name order; the messages without a file come last.
    const sorted = [...byFile.entries()].sort(([a], [b]) => (a === "" ? 1 : b === "" ? -1 : a.localeCompare(b)));
    return { visible, groups: sorted.map(([file, items]) => ({ file, items })) };
  }, [problems, shown, query, grouped, root]);

  const row = (p: Problem) => {
    const where = p.file ? `${fileOf(p)}${p.line ? `:${p.line}${p.column ? `:${p.column}` : ""}` : ""}` : "";
    return (
      <button
        type="button"
        key={p.id}
        role="listitem"
        className={`problem problem--${p.severity}`}
        disabled={!p.file}
        onClick={() => {
          selectProblem(p);
          openProblem(p);
        }}
        title={p.file ? "Open in editor" : undefined}
      >
        <span className="problem__sev">{p.severity === "note" ? "info" : p.severity}</span>
        <span className="problem__msg">{p.message}</span>
        {where && <span className="problem__where">{where}</span>}
        <span className="problem__src">
          {p.tool}
          {p.code ? ` ${p.code}` : ""} ({p.op})
        </span>
      </button>
    );
  };

  return (
    <div className="problems">
      <div className="panel-tools msg__bar" role="toolbar" aria-label="Message filters">
        <div className="msg__chips">
          {SEVERITIES.map(({ id, label, Icon }) => (
            <button key={id} type="button" className={`msg__chip msg__chip--${id}`} aria-pressed={shown[id]} onClick={() => setShown((s) => ({ ...s, [id]: !s[id] }))}>
              <Icon size={13} aria-hidden="true" />
              {label}
              <span className="msg__count">{counts[id]}</span>
            </button>
          ))}
        </div>
        <div className="logs__find">
          <Search size={13} aria-hidden="true" />
          <input type="search" className="logs__input" aria-label="Find in messages" placeholder="Find in messages" value={query} onChange={(e) => setQuery(e.target.value)} />
        </div>
        <span className="logs__spacer" />
        <Button variant="ghost" aria-pressed={grouped} onClick={() => setGrouped((g) => !g)}>
          Group by file
        </Button>
        <button type="button" className="link-btn" onClick={clearRecords} disabled={problems.length === 0}>
          Clear
        </button>
      </div>
      <div className="problems__list">
        {problems.length === 0 && <div className="empty-hint">No messages. Run Lint, Sim or Synth to check the design.</div>}
        {problems.length > 0 && groups.visible.length === 0 && <div className="empty-hint">No message matches the filters.</div>}
        {groups.groups.map((g) =>
          g.file === null ? (
            <div key="all" role="list" aria-label="Messages">
              {g.items.map(row)}
            </div>
          ) : (
            <section key={g.file} aria-label={g.file || "No file"} className="msg__group">
              <h4 className="msg__file">
                {g.file || "No file"} <span className="msg__count">{g.items.length}</span>
              </h4>
              <div role="list" aria-label={g.file || "No file"}>
                {g.items.map(row)}
              </div>
            </section>
          ),
        )}
      </div>
    </div>
  );
}

/** Error and warning count on the tab; the screen reader also gets the split. */
export function ProblemsBadge() {
  const counts = countBySeverity(useProblems());
  const total = counts.error + counts.warning;
  if (total === 0) return null;
  return (
    <span className={`badge ${counts.error > 0 ? "badge--error" : "badge--warning"}`}>
      <span aria-hidden="true">{total}</span>
      <span className="sr-only">
        {" "}
        ({counts.error} errors, {counts.warning} warnings)
      </span>
    </span>
  );
}

/** Status bar item: the same counts; one click opens the Messages tab. */
export function ProblemCounts() {
  const { error, warning } = countBySeverity(useProblems());
  const label = `${error} ${error === 1 ? "error" : "errors"}, ${warning} ${warning === 1 ? "warning" : "warnings"}`;
  return (
    <button type="button" className="msg__status" title="Open the Messages tab" aria-label={`${label}. Open Messages`} onClick={() => showBottomPanel("messages")}>
      <CircleX size={13} aria-hidden="true" />
      <span aria-hidden="true">{error}</span>
      <TriangleAlert size={13} aria-hidden="true" />
      <span aria-hidden="true">{warning}</span>
    </button>
  );
}
