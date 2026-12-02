// Import the editor core only (not `monaco-editor`'s package root), which would pull
// in every built-in language contribution (TypeScript, Python, Rust, ...) — we only
// want the bare editor plus our own HDL Monarch languages below.
import * as monaco from "monaco-editor/editor/editor.api";
// Vite's `?worker` import gives us a bundled, offline worker — no CDN fetch, which
// matters since the app has to work with zero network access.
import EditorWorker from "monaco-editor/editor/editor.worker?worker";

import { verilogLanguage, verilogLanguageId, systemVerilogLanguageId } from "./languages/verilog.ts";

let configured = false;

export function configureMonacoEnvironment(): void {
  if (configured) return;
  configured = true;

  self.MonacoEnvironment = {
    getWorker() {
      return new EditorWorker();
    },
  };

  monaco.languages.register({ id: verilogLanguageId, extensions: [".v", ".vh"], aliases: ["Verilog"] });
  monaco.languages.register({
    id: systemVerilogLanguageId,
    extensions: [".sv", ".svh"],
    aliases: ["SystemVerilog"],
  });

  monaco.languages.setMonarchTokensProvider(verilogLanguageId, verilogLanguage);
  monaco.languages.setMonarchTokensProvider(systemVerilogLanguageId, verilogLanguage);
}

export function languageIdForFileName(name: string): string {
  const lower = name.toLowerCase();
  if (lower.endsWith(".sv") || lower.endsWith(".svh")) return systemVerilogLanguageId;
  if (lower.endsWith(".v") || lower.endsWith(".vh")) return verilogLanguageId;
  return "plaintext";
}

export { monaco };
