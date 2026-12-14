import { useEffect, useState } from "react";

import { runCommand } from "../../core/registry.ts";
import { hasEngineFiles, openEngineDialog, openNewProject, pickAndOpenProject, useProject, useProjectRoot } from "../project/api.ts";
import { opStatus } from "../runs/status.ts";
import { useProjectStatus } from "../stages/api.ts";
import { openRecent, removeRecent, shareToCommunity, useRecent, useSummary } from "./api.ts";
import { CurrentProjectCard, HealthCard, LastRunCard, LearningBanner, QuickStart, RecentTable, Welcome } from "./cards.tsx";

const useSimStatus = opStatus("sim");
const useSynthStatus = opStatus("synth");

/** Why a run tile is disabled, or null. */
function reason(root: string | null, enabled: boolean): string | null {
  if (!root) return "Open a project first";
  return enabled ? null : "Another run is in progress";
}

export function HomeTab() {
  const root = useProjectRoot();
  const { info } = useProject();
  const summary = useSummary();
  const status = useProjectStatus();
  const recent = useRecent();
  const sim = useSimStatus();
  const synth = useSynthStatus();
  const [engine, setEngine] = useState(false);
  useEffect(() => {
    let live = true;
    void hasEngineFiles().then((has) => live && setEngine(has));
    return () => {
      live = false;
    };
  }, []);
  const learning = summary?.pdk_class === "learning" || status.pdk_class === "learning";

  return (
    <div className="home ui-scope">
      <Welcome project={info?.name ?? null} />
      {root && learning && <LearningBanner note={summary?.learning_note ?? status.learning_note} />}
      <QuickStart
        simReason={reason(root, sim.enabled)}
        synthReason={reason(root, synth.enabled)}
        onNew={openNewProject}
        onOpen={() => void pickAndOpenProject()}
        onEngine={engine ? openEngineDialog : undefined}
        onSim={() => void runCommand("run.sim")}
        onSynth={() => void runCommand("run.synth")}
      />
      <RecentTable rows={recent} onOpen={(p) => void openRecent(p)} onRemove={(p) => void removeRecent(p)} />
      {root && (
        <div className="home-grid">
          <CurrentProjectCard summary={summary} onShare={root ? shareToCommunity : undefined} />
          <LastRunCard summary={summary} />
          <HealthCard status={status} />
        </div>
      )}
    </div>
  );
}
