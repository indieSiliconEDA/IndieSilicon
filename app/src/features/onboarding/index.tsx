import { registerFeature } from "../../core/registry.ts";
import { inTauri } from "../../ipc/index.ts";
import { WIZARD_TAB, openWizard, startOnboarding } from "./api.ts";
import { WizardView } from "./WizardView.tsx";

// First-run wizard (task 9E). Opens by itself until it was finished or dismissed; the command
// opens it again at any time.
registerFeature({
  id: "onboarding",
  tabViews: [{ kind: WIZARD_TAB.kind, component: WizardView }],
  commands: [{ id: "onboarding.open", title: "Set up IndieSilicon", run: openWizard }],
  init() {
    if (inTauri()) void startOnboarding();
  },
});
