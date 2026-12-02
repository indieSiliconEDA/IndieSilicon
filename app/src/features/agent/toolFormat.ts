// Small formatting helpers for tool cards.

export function formatDuration(ms: number): string {
  if (ms < 1000) return `${ms} ms`;
  const s = ms / 1000;
  return s < 10 ? `${s.toFixed(1)} s` : `${Math.round(s)} s`;
}

/** One-line hint of what the call was about: its path, query or op. */
export function summarizeInput(input: unknown): string {
  if (typeof input !== "object" || input === null) return "";
  const o = input as Record<string, unknown>;
  for (const key of ["path", "query", "pattern", "op", "run_id"]) {
    if (typeof o[key] === "string") return o[key] as string;
  }
  return "";
}
