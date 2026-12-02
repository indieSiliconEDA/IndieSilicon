import { registerFeature } from "../../core/registry.ts";
import { ALL_STAGES } from "../../core/stages.ts";
import { ProblemCounts, ProblemsBadge, ProblemsPanel } from "./ProblemsPanel.tsx";

registerFeature({
  id: "problems",
  // The Messages tab (it was the Problems panel). Layouts saved with the old id `problems` are mapped in core/layout.ts.
  bottomPanels: [{ id: "messages", label: "Messages", order: 14, stages: ALL_STAGES, component: ProblemsPanel, Badge: ProblemsBadge }],
  statusItems: [{ id: "problems.counts", side: "left", order: 10, component: ProblemCounts }],
});
