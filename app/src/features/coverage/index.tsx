import { registerFeature } from "../../core/registry.ts";
import { inTauri } from "../../ipc/index.ts";
import { icons } from "../../ui/index.ts";
import { runCoverage, startCoverage, toggleCoverage } from "./api.ts";
import { CoverageView } from "./CoverageView.tsx";
import { installGutter } from "./gutter.ts";
import { CoverageStatus } from "./StatusItem.tsx";
import "./coverage.css";

registerFeature({
  id: "coverage",
  activities: [{ id: "coverage", label: "Coverage", icon: <icons.ShieldCheck size={22} />, order: 26, stages: ["verify"], view: CoverageView }],
  statusItems: [{ id: "coverage.summary", side: "right", order: 25, component: CoverageStatus }],
  commands: [
    { id: "coverage.toggle", title: "Show or hide coverage", run: () => toggleCoverage() },
    { id: "coverage.run", title: "Run the simulation with coverage", run: () => runCoverage() },
  ],
  init() {
    if (!inTauri()) return;
    const offRuns = startCoverage();
    let offGutter: (() => void) | undefined;
    let stopped = false;
    void installGutter().then(
      (off) => (stopped ? off() : (offGutter = off)),
      () => undefined,
    );
    return () => {
      stopped = true;
      offRuns();
      offGutter?.();
    };
  },
});
