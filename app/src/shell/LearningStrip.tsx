import { useStage } from "../core/layout.ts";
import { useProjectStatus } from "../features/stages/api.ts";
import { StatusPill } from "../ui/index.ts";

/** Rule 5: on Implement and Analyze a Learning PDK says so. The wording comes from the core. */
export function LearningStrip() {
  const stage = useStage();
  const { pdk_class, learning_note } = useProjectStatus();
  if (pdk_class !== "learning" || (stage !== "implement" && stage !== "analyze")) return null;
  return (
    <div className="learningstrip" role="note">
      <StatusPill status="learning">Learning PDK</StatusPill>
      {learning_note && <span>{learning_note}</span>}
    </div>
  );
}
