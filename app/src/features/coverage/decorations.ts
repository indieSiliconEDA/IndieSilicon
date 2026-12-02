// Pure part of the editor gutter: which lines get which mark. No Monaco here, so it is unit tested.

import type { FileMarks } from "./api.ts";

export interface Mark {
  line: number;
  kind: "hit" | "miss";
}

/** The marks of a file, limited to lines the file has (the report may be older than the edit). */
export function marksFor(file: FileMarks | null, lineCount: number): Mark[] {
  if (!file) return [];
  const marks: Mark[] = [];
  for (const line of file.hit) if (line >= 1 && line <= lineCount) marks.push({ line, kind: "hit" });
  // A line listed as both (several records of one line) counts as hit.
  const hit = new Set(file.hit);
  for (const line of file.miss) if (line >= 1 && line <= lineCount && !hit.has(line)) marks.push({ line, kind: "miss" });
  return marks.sort((a, b) => a.line - b.line);
}
