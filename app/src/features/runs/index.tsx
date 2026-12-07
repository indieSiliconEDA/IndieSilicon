import { registerFeature, runCommand } from "../../core/registry.ts";
import { ALL_STAGES } from "../../core/stages.ts";
import { api, inTauri } from "../../ipc/index.ts";
import { icons } from "../../ui/index.ts";
import { projectStore, refreshTree } from "../project/api.ts";
import { cancelCurrent, handleRunEvent, handleRunFinished, onRunFinished, startOp } from "./api.ts";
import { startRunsDock } from "./dock.ts";
import { LogsPanel } from "./LogsPanel.tsx";
import { RunsPanel } from "./RunsPanel.tsx";
import { RunStatus } from "./RunsUi.tsx";
import { opStatus, useCancelStatus } from "./status.ts";

/** Run: the testbench ([sim]); a project with only cocotb tests ([test]) runs those instead. */
function runMain(): void {
  const info = projectStore.get().info;
  if (info && info.has_sim === false && info.has_tests) void runCommand("tests.runAll");
  else void startOp("sim");
}

registerFeature({
  id: "runs",
  // Runs | Logs | Messages | Trace | Terminal (docs/ui-roadmap.md U4). Logs replaces the old Output panel.
  bottomPanels: [
    { id: "runs", label: "Runs", order: 10, stages: ALL_STAGES, component: RunsPanel },
    { id: "logs", label: "Logs", order: 12, stages: ALL_STAGES, component: LogsPanel },
  ],
  toolbar: [
    { id: "run.lint", label: "Lint", title: "Lint: a quick check of the Verilog for mistakes and risky code, without simulating", icon: <icons.Hammer size={14} />, order: 10, stages: ["design", "verify"], group: "run", useStatus: opStatus("lint"), run: () => startOp("lint") },
    { id: "run.sim", label: "Run", title: "Run the simulation: compile and run the testbench (F5)", icon: <icons.Play size={14} />, order: 20, stages: ALL_STAGES, group: "run", primary: true, useStatus: opStatus("sim"), run: runMain },
    { id: "run.synth", label: "Synth", title: "Run generic Yosys synthesis", icon: <icons.AudioWaveform size={14} />, order: 30, stages: ["synthesize"], group: "run", useStatus: opStatus("synth"), run: () => startOp("synth") },
    { id: "run.cancel", label: "Cancel", title: "Stop the running operation", icon: <icons.Square size={14} />, order: 40, stages: ALL_STAGES, group: "run", useStatus: useCancelStatus, run: () => cancelCurrent() },
  ],
  statusItems: [{ id: "runs.last", side: "right", order: 10, component: RunStatus }],
  commands: [
    { id: "run.lint", title: "Lint", run: () => startOp("lint") },
    { id: "run.sim", title: "Simulate", run: runMain },
    { id: "run.synth", title: "Synthesize", run: () => startOp("synth") },
    { id: "run.cancel", title: "Cancel the running operation", run: () => cancelCurrent() },
  ],
  init() {
    const offDock = startRunsDock();
    if (!inTauri()) return offDock;
    const subs = [api.onRunEvent((p) => handleRunEvent(p.run_id, p.event)), api.onRunFinished((p) => handleRunFinished(p))];
    // A run creates files under runs/; show them in the project tree without a manual refresh.
    const offTree = onRunFinished(() => void refreshTree());
    return () => {
      offDock();
      offTree();
      for (const s of subs) void s.then((off) => off());
    };
  },
});
