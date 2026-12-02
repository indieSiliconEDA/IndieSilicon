// Shows diagnostics from the latest runs as Monaco markers (squiggles and the gutter).

import { pathKey, resolveAgainst } from "../../../core/paths.ts";
import { getProblems, subscribeProblems } from "../../problems/api.ts";
import { getProjectRoot } from "../../project/api.ts";
import { forEachModel, onModelsChanged } from "./models.ts";
import { monaco } from "./setup.ts";

const OWNER = "indie";

const SEVERITY = {
  error: monaco.MarkerSeverity.Error,
  warning: monaco.MarkerSeverity.Warning,
  note: monaco.MarkerSeverity.Info,
} as const;

export function syncMarkers(): void {
  const root = getProjectRoot() ?? "";
  const byFile = new Map<string, ReturnType<typeof getProblems>>();
  for (const p of getProblems()) {
    // Language-server problems set their own, exact markers (editor/lsp/binding.ts).
    if (!p.file || p.op === "lsp") continue;
    const key = pathKey(resolveAgainst(root, p.file));
    const list = byFile.get(key);
    if (list) list.push(p);
    else byFile.set(key, [p]);
  }

  forEachModel(({ key, model }) => {
    const markers: monaco.editor.IMarkerData[] = (byFile.get(key) ?? []).map((p) => {
      const lines = model.getLineCount();
      const line = Math.min(Math.max(p.line ?? 1, 1), lines);
      const maxCol = model.getLineMaxColumn(line);
      const startColumn = Math.min(Math.max(p.column ?? 1, 1), maxCol);
      // Underline the word at the column, or the rest of the line when only the line is known.
      const word = p.column ? model.getWordAtPosition({ lineNumber: line, column: startColumn }) : null;
      const endColumn = word ? word.endColumn : p.column ? Math.min(startColumn + 1, maxCol) : maxCol;
      return {
        severity: SEVERITY[p.severity],
        message: p.message,
        source: p.tool,
        code: p.code,
        startLineNumber: line,
        startColumn,
        endLineNumber: line,
        endColumn: Math.max(endColumn, startColumn),
      };
    });
    monaco.editor.setModelMarkers(model, OWNER, markers);
  });
}

/** Keeps markers in sync with problems and models. Returns a cleanup. */
export function startMarkerSync(): () => void {
  const offs = [subscribeProblems(syncMarkers), onModelsChanged(syncMarkers)];
  syncMarkers();
  return () => offs.forEach((off) => off());
}
