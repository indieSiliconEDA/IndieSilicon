import { registerFeature } from "../../core/registry.ts";
import { onTabClosed } from "../../core/tabs.ts";
import { addBeforeRunHook } from "../runs/api.ts";
import { inTauri } from "../../ipc/index.ts";
import { closeBuffer, saveActive, saveAll } from "./api.ts";
import { startDiskWatch } from "./diskWatch.ts";
import { EditorErrorStatus } from "./EditorErrorStatus.tsx";
import { FileTab } from "./FileTab.tsx";
import { startMarkerSync } from "./monaco/markers.ts";
import "./editor.css";

registerFeature({
  id: "editor",
  tabViews: [{ kind: "file", component: FileTab }],
  statusItems: [{ id: "editor.error", side: "left", order: 90, component: EditorErrorStatus }],
  commands: [
    { id: "editor.save", title: "Save file", run: () => saveActive() },
    { id: "editor.saveAll", title: "Save all files", run: () => saveAll() },
  ],
  init() {
    const offs = [
      onTabClosed((tab) => {
        if (tab.kind === "file") closeBuffer(String(tab.params?.["key"]));
      }),
      // Runs operate on the files on disk, so write the human's pending edits first.
      addBeforeRunHook(saveAll),
      startMarkerSync(),
      // Files changed in the terminal while open here: clean tabs follow the disk.
      ...(inTauri() ? [startDiskWatch()] : []),
    ];
    // Ctrl+S / Cmd+S saves the active file; stop the webview from treating it as "save page".
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "s") {
        e.preventDefault();
        void saveActive().catch(() => undefined);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
      offs.forEach((off) => off());
    };
  },
});
