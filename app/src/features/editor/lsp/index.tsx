// Language features in the editor (task 2E): live diagnostics, hover, go to definition,
// completion and an outline from slang-server, and Verible formatting, all through the Rust
// side's `indie_lsp::LspBridge` over Tauri IPC (`bridge.ts`). Only the human's editor uses it.
//
// Switched on by one line in `features/index.ts`. The shared code it needed to touch is small:
//   editor/api.ts             `addBeforeSaveHook` (format on save runs through it)
//   problems/api.ts           `setLiveProblems` (slang's diagnostics appear in the Problems panel)
//   editor/monaco/markers.ts  skips problems of op "lsp" (this feature sets exact markers itself)

import { registerFeature } from "../../../core/registry.ts";
import { api, inTauri } from "../../../ipc/index.ts";
import type { Diagnostic } from "../../../ipc/index.ts";
import { setLiveProblems } from "../../problems/api.ts";
import { projectStore } from "../../project/api.ts";
import { addBeforeSaveHook, openFile } from "../api.ts";
import { forEachModel } from "../monaco/models.ts";
import { monaco } from "../monaco/setup.ts";
import { bindMonaco } from "./binding.ts";
import type { SlangProblem } from "./binding.ts";
import "./contributions.ts";
import { formatBeforeSave, formatModel, formatStore, registerFormatting, setFormatOnSave } from "./format.ts";
import { noteDocumentChanged, startOutline } from "./outline.ts";
import { OutlineIcon, OutlineView } from "./OutlineView.tsx";
import { restartSession, startSession, stopSession } from "./session.ts";
import { FormatStatus, LspStatus } from "./status.tsx";
import "./lsp.css";

/** The `op` of the Problems entries that come from the language server. */
const SOURCE = "lsp";

function toDiagnostic(p: SlangProblem): Diagnostic {
  return {
    severity: p.severity,
    tool: "slang",
    file: p.file,
    line: p.line,
    column: p.column,
    ...(p.code ? { code: p.code } : {}),
    message: p.message,
  };
}

function focusedModel() {
  const editors = monaco.editor.getEditors();
  const ed = editors.find((e) => e.hasTextFocus()) ?? editors.find((e) => e.getModel() !== null);
  return ed?.getModel() ?? null;
}

registerFeature({
  id: "lsp",
  activities: [{ id: "outline", label: "Outline", icon: <OutlineIcon />, order: 20, stages: ["design"], view: OutlineView }],
  statusItems: [
    { id: "lsp.status", side: "right", order: 20, component: LspStatus },
    { id: "lsp.format", side: "right", order: 30, component: FormatStatus },
  ],
  commands: [
    {
      id: "lsp.formatDocument",
      title: "Format document",
      run: async () => {
        const model = focusedModel();
        if (model) await formatModel(model);
      },
    },
    { id: "lsp.toggleFormatOnSave", title: "Toggle format on save", run: () => setFormatOnSave(!formatStore.get().onSave) },
    { id: "lsp.restart", title: "Restart the language server", run: () => restartSession() },
  ],
  init() {
    // `npm run dev` in a plain browser has no backend; there is nothing to start.
    if (!inTauri()) return;
    const binding = bindMonaco({
      monaco,
      readFile: (path) => api.readFile(path),
      openFile: (path, at) => openFile(path, at),
      setProblems: (list) => setLiveProblems(SOURCE, list.map(toDiagnostic)),
      documentChanged: noteDocumentChanged,
    });
    const offFormatting = registerFormatting(monaco);
    const offSave = addBeforeSaveHook((key) => {
      let found: Parameters<typeof formatBeforeSave>[0];
      forEachModel((e) => {
        if (e.key === key) found = e.model;
      });
      return formatBeforeSave(found);
    });
    const offOutline = startOutline();

    // One server per open project. Opening another project, or re-opening this one after a
    // settings change (a new toolchain), replaces it.
    let last = projectStore.get().info;
    const apply = (info: typeof last) => {
      if (info) void startSession(info.root);
      else void stopSession();
    };
    apply(last);
    const offProject = projectStore.subscribe(() => {
      const info = projectStore.get().info;
      if (info === last) return;
      last = info;
      apply(info);
    });

    return () => {
      offProject();
      offOutline();
      offSave();
      offFormatting.dispose();
      binding.dispose();
      void stopSession();
    };
  },
});
