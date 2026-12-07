import { useEffect, useRef } from "react";

import { themeStore, useTheme } from "../../core/theme.ts";
import type { TabDescriptor } from "../../core/registry.ts";
import { getBuffer, revealStore } from "./api.ts";
import { ensureModel } from "./monaco/models.ts";
import { configureMonacoEnvironment, monaco } from "./monaco/setup.ts";
import { applyMonacoTheme, monacoThemeName } from "./monaco/theme.ts";



/** A Monaco editor on the model of one file. Mounted only while its tab is active. */
export function FileTab({ tab }: { tab: TabDescriptor }) {
  const key = String(tab.params?.["key"]);
  const container = useRef<HTMLDivElement | null>(null);
  const theme = useTheme();

  useEffect(() => {
    const buf = getBuffer(key);
    const host = container.current;
    if (!buf || !host) return;
    configureMonacoEnvironment();
    applyMonacoTheme(themeStore.get());
    const entry = ensureModel(buf);
    const editor = monaco.editor.create(host, {
      model: entry.model,
      automaticLayout: true,
      theme: monacoThemeName(themeStore.get()),
      minimap: { enabled: false },
      fontSize: 13,
      fontFamily: "'Cascadia Code', 'Fira Code', Consolas, monospace",
      glyphMargin: true,
      scrollBeyondLastLine: false,
    });
    if (entry.viewState) editor.restoreViewState(entry.viewState);
    // Ctrl+R redoes (the window-level handler stops it reloading the app).
    editor.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyR, () => editor.trigger("keyboard", "redo", null));

    // Applies a pending "go to line:column" for this file (Problems panel, agent, ...).
    let handled = 0;
    const reveal = () => {
      const r = revealStore.get();
      if (!r || r.key !== key || r.nonce === handled) return;
      handled = r.nonce;
      const lineNumber = Math.min(Math.max(r.line, 1), entry.model.getLineCount());
      const column = Math.min(Math.max(r.column, 1), entry.model.getLineMaxColumn(lineNumber));
      editor.setPosition({ lineNumber, column });
      editor.revealLineInCenter(lineNumber);
      editor.focus();
    };
    const off = revealStore.subscribe(reveal);
    reveal();
    if (!revealStore.get()) editor.focus();

    return () => {
      off();
      entry.viewState = editor.saveViewState();
      editor.dispose();
    };
  }, [key]);

  useEffect(() => {
    applyMonacoTheme(theme);
  }, [theme]);

  return <div ref={container} className="monaco-host" data-testid="monaco-host" />;
}
