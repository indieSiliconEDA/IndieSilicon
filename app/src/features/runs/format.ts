// Display text for the Runs table (presentation only; the values come from the core).

const TASKS: Record<string, string> = {
  lint: "Lint",
  sim: "Simulate",
  synth: "Synthesize",
  test: "Tests",
  formal: "Formal",
  equiv: "Equivalence",
  gls: "Gate-level sim",
  sta: "Timing",
  flow: "Flow",
  schematic: "Schematic",
  hierarchy: "Hierarchy",
};

export function taskLabel(op: string): string {
  return TASKS[op] ?? op.charAt(0).toUpperCase() + op.slice(1);
}

/** `850 ms`, `4.2 s`, `3 m 05 s`. */
export function fmtDuration(ms: number): string {
  if (ms >= 60_000) return `${Math.floor(ms / 60_000)} m ${String(Math.floor((ms % 60_000) / 1000)).padStart(2, "0")} s`;
  if (ms >= 1000) return `${(ms / 1000).toFixed(1)} s`;
  return `${Math.round(ms)} ms`;
}

/** Local `2026-11-26 10:00`; a dash when the run has no start time. */
export function fmtStart(iso: string | null): string {
  const d = iso ? new Date(iso) : null;
  if (!d || Number.isNaN(d.getTime())) return "-";
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

const kindOf = (text: string): "stdout" | "command" | "info" => (text.startsWith("$ [") ? "command" : text.startsWith("[indie]") ? "info" : "stdout");

/** The lines of a `log.txt` (no trailing empty line, no carriage returns). */
export function splitLog(text: string): { kind: "stdout" | "command" | "info"; text: string }[] {
  const parts = text.split("\n");
  if (parts.at(-1) === "") parts.pop();
  return parts.map((t) => {
    const line = t.endsWith("\r") ? t.slice(0, -1) : t;
    return { kind: kindOf(line), text: line };
  });
}

/** Indexes of the lines that contain `query` (case-insensitive); none for an empty query. */
export function findLines(lines: readonly { text: string }[], query: string): number[] {
  const q = query.toLowerCase();
  const out: number[] = [];
  if (q) lines.forEach((l, i) => l.text.toLowerCase().includes(q) && out.push(i));
  return out;
}
