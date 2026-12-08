import { icons } from "../../ui/index.ts";
import { registerFeature } from "../../core/registry.ts";
import { inTauri } from "../../ipc/index.ts";
import { projectStore } from "../project/api.ts";
import "./agent.css";
import { ACTIVITY_ID, askAgent, failedRun, explainRun, followDefaultModel, handleAgentPayload, refreshStatus, resetChat, startNewChat, stopTurn } from "./api.ts";
import { agentBridge } from "./bridge.ts";
import { AgentPanel } from "./AgentPanel.tsx";
import { DIFF_TAB_KIND, DiffTab } from "./EditCard.tsx";
import { installEditorRefresh } from "./editorRefresh.ts";
import { ExplainStatus } from "./ExplainStatus.tsx";
import { showActivity } from "../../core/layout.ts";
import { onModelChosen } from "../assistant/api.ts";

registerFeature({
  id: "agent",
  activities: [{ id: ACTIVITY_ID, label: "AI assistant", icon: <icons.MessageSquare size={22} />, side: "right", order: 10, stages: ["design"], view: AgentPanel }],
  statusItems: [{ id: "agent.explain", side: "right", order: 20, component: ExplainStatus }],
  tabViews: [{ kind: DIFF_TAB_KIND, component: DiffTab }],
  commands: [
    { id: "agent.open", title: "Open the AI assistant", run: () => showActivity("right", ACTIVITY_ID) },
    { id: "agent.newChat", title: "AI assistant: new chat", run: () => startNewChat() },
    { id: "agent.stop", title: "AI assistant: stop", run: () => stopTurn() },
    {
      id: "agent.explainFailure",
      title: "AI assistant: explain the last failed run",
      run: () => {
        const failed = failedRun();
        return failed ? explainRun(failed) : askAgent("Why did the last run fail?");
      },
    },
  ],
  init() {
    if (!inTauri()) return;
    const offEditor = installEditorRefresh();
    const listening = agentBridge.onEvent(handleAgentPayload);
    // Another project is another conversation (Rust drops its side when it sees the new root).
    let root = projectStore.get().info?.root ?? null;
    const offProject = projectStore.subscribe(() => {
      const next = projectStore.get().info?.root ?? null;
      if (next === root) return;
      root = next;
      void resetChat().then(refreshStatus);
    });
    void refreshStatus();
    // Choosing Claude or a local model in the model picker changes what the panel needs (a key, or none).
    const offChoice = onModelChosen(() => followDefaultModel().then(refreshStatus));
    return () => {
      offChoice();
      offEditor();
      offProject();
      void listening.then((off) => off());
    };
  },
});
