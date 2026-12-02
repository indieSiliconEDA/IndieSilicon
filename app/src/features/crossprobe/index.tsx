import { registerFeature } from "../../core/registry.ts";
import { ALL_STAGES } from "../../core/stages.ts";
import { inTauri } from "../../ipc/index.ts";
import { setSignalResolver } from "../waveform/api.ts";
import { installEditorActions, traceFromCurrentEditor } from "./editorActions.ts";
import { ensureIndex, installAutoRebuild } from "./session.ts";
import { PANEL_ID } from "./trace.ts";
import { TracePanel } from "./TracePanel.tsx";
import { installWaveformEvents, resolveForWaveform } from "./waveform.ts";
import "./crossprobe.css";

registerFeature({
  id: "crossprobe",
  bottomPanels: [{ id: PANEL_ID, label: "Trace", order: 25, stages: ALL_STAGES, component: TracePanel }],
  commands: [
    { id: "crossprobe.showDrivers", title: "Show drivers of the signal under the cursor", run: () => traceFromCurrentEditor("drivers") },
    { id: "crossprobe.showLoads", title: "Show loads of the signal under the cursor", run: () => traceFromCurrentEditor("loads") },
    { id: "crossprobe.rebuild", title: "Rebuild the design hierarchy index", run: async () => void (await ensureIndex({ force: true })) },
  ],
  init() {
    // "Add to waveform" resolves through the index instead of guessing the instance.
    const prevResolver = setSignalResolver(resolveForWaveform);
    const offWave = installWaveformEvents();
    let offAuto: (() => void) | undefined;
    let offEditor: (() => void) | undefined;
    let stopped = false;
    if (inTauri()) {
      offAuto = installAutoRebuild();
      void installEditorActions().then(
        (off) => (stopped ? off() : (offEditor = off)),
        () => undefined,
      );
    }
    return () => {
      stopped = true;
      setSignalResolver(prevResolver);
      offWave();
      offAuto?.();
      offEditor?.();
    };
  },
});
