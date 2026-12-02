import { StatusButton } from "../panel/StatusButton.tsx";
import { icons } from "../../ui/index.ts";
import { CitationDialog } from "./Sources.tsx";
import { ModelManager } from "./ModelManager.tsx";
import { openModelManager, useModel } from "./api.ts";
import { barText, stateOf } from "./view.ts";

/** Status bar: "Assistant: <provider> <model>". It also hosts the dialogs the assistant opens (always mounted). */
export function AssistantStatus() {
  const status = useModel((s) => s.status);
  const tone = status ? stateOf(status).tone : "ok";
  const t = tone === "ok" ? "ok" : tone === "error" ? "error" : "warn";
  return (
    <>
      <StatusButton tone={status ? t : "muted"} icon={<icons.Bot size={12} aria-hidden="true" />} title="Which model answers. Click to choose or set one up." onClick={openModelManager}>
        {barText(status)}
      </StatusButton>
      <ModelManager />
      <CitationDialog />
    </>
  );
}
