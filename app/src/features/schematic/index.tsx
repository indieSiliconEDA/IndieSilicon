import { registerFeature } from "../../core/registry.ts";
import { inTauri } from "../../ipc/index.ts";
import { useProjectRoot } from "../project/api.ts";
import { onRunFinished } from "../runs/api.ts";
import { SCHEMATIC_TAB_KIND, generateSchematic, isSchematicOpen, openSchematic, schematicStore } from "./api.ts";
import { currentEditor, installEditorSync, showCursorLine } from "./editorSync.ts";
import { icons } from "../../ui/index.ts";
import { SchematicTab } from "./SchematicTab.tsx";

registerFeature({
  id: "schematic",
  tabViews: [{ kind: SCHEMATIC_TAB_KIND, component: SchematicTab, keepAlive: true }],
  toolbar: [
    {
      id: "schematic.open",
      label: "Schematic",
      title: "Show the design as a schematic (RTL level, from Yosys)",
      icon: <icons.CircuitBoard size={14} />,
      order: 35,
      stages: ["synthesize"],
      group: "run",
      useStatus: () => ({ enabled: useProjectRoot() !== null }),
      run: () => openSchematic(),
    },
  ],
  commands: [
    { id: "schematic.open", title: "Open the schematic", run: () => openSchematic() },
    { id: "schematic.refresh", title: "Rebuild the schematic", run: () => openSchematic({ refresh: true }) },
    {
      id: "schematic.showLine",
      title: "Show the cursor line in the schematic",
      run: async () => {
        const ed = await currentEditor();
        if (ed) await showCursorLine(ed);
      },
    },
  ],
  init() {
    // A synthesis run means the sources changed or just built: keep a shown schematic current.
    const offRuns = onRunFinished((record) => {
      const s = schematicStore.get();
      if (record.op === "synth" && (isSchematicOpen() || s.data !== null) && s.status !== "running") void generateSchematic();
    });
    let offEditor: (() => void) | undefined;
    let stopped = false;
    if (inTauri()) {
      void installEditorSync().then(
        (off) => (stopped ? off() : (offEditor = off)),
        () => undefined,
      );
    }
    return () => {
      stopped = true;
      offRuns();
      offEditor?.();
    };
  },
});
