import { registerFeature } from "../../core/registry.ts";
import { tabsStore } from "../../core/tabs.ts";
import { inTauri } from "../../ipc/index.ts";
import { onRunFinished } from "../runs/api.ts";
import { WAVEFORM_TAB_KIND, getView, tabIdFor, trackActiveWaveform, waveformActionFor } from "./api.ts";
import { addFromEditor, currentEditor, installEditorAction } from "./editorAction.ts";
import { WaveformTab } from "./WaveformTab.tsx";
import "./waveform.css";

/** A rerun rewrote a waveform that is open: read it again, keeping the signals on screen. */
function reloadOpenViewers(record: Parameters<Parameters<typeof onRunFinished>[0]>[0]): void {
  const action = waveformActionFor(record);
  if (!action) return;
  const id = tabIdFor(action.path);
  if (!tabsStore.get().tabs.some((t) => t.id === id)) return;
  getView(id)?.control.reload().catch(() => undefined);
}

registerFeature({
  id: "waveform",
  // The viewer is a WebAssembly app: keep it alive while another tab is in front.
  tabViews: [{ kind: WAVEFORM_TAB_KIND, component: WaveformTab, keepAlive: true }],
  commands: [
    {
      id: "waveform.addIdentifier",
      title: "Add the identifier under the cursor to the waveform",
      run: async () => {
        const ed = await currentEditor();
        if (ed) await addFromEditor(ed);
      },
    },
  ],
  init() {
    const offTrack = trackActiveWaveform();
    const offRuns = onRunFinished(reloadOpenViewers);
    let offEditor: (() => void) | undefined;
    let stopped = false;
    if (inTauri()) {
      void installEditorAction().then(
        (off) => (stopped ? off() : (offEditor = off)),
        () => undefined,
      );
    }
    return () => {
      stopped = true;
      offTrack();
      offRuns();
      offEditor?.();
    };
  },
});
