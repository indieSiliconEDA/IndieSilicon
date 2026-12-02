import { registerFeature } from "../../core/registry.ts";
import { openTab } from "../../core/tabs.ts";
import { icons } from "../../ui/index.ts";
import { showDrcInLayout, showPathInLayout } from "../layout/api.ts";
import { SignoffBrowser } from "../workspaces/synth-impl-analyze/SignoffBrowser.tsx";
import { signoffStore } from "./api.ts";
import { SignoffView } from "./SignoffView.tsx";
import "./signoff.css";

function openSignoff(): void {
  openTab({ id: "signoff", kind: "signoff", title: "Signoff" });
}

registerFeature({
  id: "signoff",
  activities: [{ id: "signoff", label: "Signoff", icon: <icons.ShieldCheck size={22} />, order: 27, stages: ["analyze"], view: SignoffBrowser }],
  // Task 8C: the layout feature shows the marker or the path of the run that is on the page.
  tabViews: [
    {
      kind: "signoff",
      component: () => (
        <SignoffView
          onShowInLayout={(rule, box) => void showDrcInLayout(signoffStore.get().report?.run_dir ?? null, rule, box)}
          onShowPathInLayout={(pins) => void showPathInLayout(signoffStore.get().report?.run_dir ?? null, pins)}
        />
      ),
    },
  ],
  commands: [{ id: "signoff.open", title: "Open the signoff page", run: openSignoff }],
});
