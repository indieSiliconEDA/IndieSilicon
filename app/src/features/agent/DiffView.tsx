// A read-only Monaco diff editor for one proposed edit: the file on disk on the left, the
// agent's version on the right. Loaded lazily (see EditCard) so Monaco stays out of the
// first paint and out of component tests.

import { useEffect, useRef } from "react";

import { baseName } from "../../core/paths.ts";
import { themeStore, useTheme } from "../../core/theme.ts";
import { configureMonacoEnvironment, languageIdForFileName, monaco } from "../editor/monaco/setup.ts";
import { applyMonacoTheme, monacoThemeName } from "../editor/monaco/theme.ts";

export interface DiffViewProps {
  path: string;
  original: string;
  modified: string;
  height: number;
  /** false shows one column with the changes inline. */
  sideBySide: boolean;
}



export default function DiffView({ path, original, modified, height, sideBySide }: DiffViewProps) {
  const host = useRef<HTMLDivElement | null>(null);
  const editor = useRef<monaco.editor.IStandaloneDiffEditor | null>(null);
  const theme = useTheme();
  // The editor is created once per text; the layout toggle is applied by its own effect.
  const initialSideBySide = useRef(sideBySide);

  useEffect(() => {
    const el = host.current;
    if (!el) return;
    configureMonacoEnvironment();
    applyMonacoTheme(themeStore.get());
    const language = languageIdForFileName(baseName(path));
    // Anonymous models: they are not files the editor knows about.
    const originalModel = monaco.editor.createModel(original, language);
    const modifiedModel = monaco.editor.createModel(modified, language);
    const diff = monaco.editor.createDiffEditor(el, {
      automaticLayout: true,
      readOnly: true,
      originalEditable: false,
      theme: monacoThemeName(themeStore.get()),
      renderSideBySide: initialSideBySide.current,
      // The side bar is narrow; Monaco would otherwise fall back to the inline view by itself.
      useInlineViewWhenSpaceIsLimited: false,
      renderOverviewRuler: false,
      minimap: { enabled: false },
      scrollBeyondLastLine: false,
      fontSize: 12,
      fontFamily: "'Cascadia Code', 'Fira Code', Consolas, monospace",
      hideUnchangedRegions: { enabled: true, contextLineCount: 3, minimumLineCount: 4 },
    });
    diff.setModel({ original: originalModel, modified: modifiedModel });
    editor.current = diff;
    return () => {
      editor.current = null;
      diff.dispose();
      originalModel.dispose();
      modifiedModel.dispose();
    };
  }, [path, original, modified]);

  useEffect(() => {
    editor.current?.updateOptions({ renderSideBySide: sideBySide });
  }, [sideBySide]);

  useEffect(() => {
    applyMonacoTheme(theme);
  }, [theme]);

  return <div ref={host} className="agent-diff__editor" style={{ height }} data-testid="agent-diff" />;
}
