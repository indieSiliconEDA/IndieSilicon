import { icons } from "../../ui/index.ts";
import { registerFeature } from "../../core/registry.ts";
import { ALL_STAGES } from "../../core/stages.ts";
import { openTab } from "../../core/tabs.ts";
import { DoctorView } from "./DoctorView.tsx";

function openDoctor(): void {
  openTab({ id: "doctor", kind: "doctor", title: "Doctor" });
}

registerFeature({
  id: "doctor",
  activities: [{ id: "doctor", label: "Doctor", icon: <icons.Stethoscope size={22} />, order: 90, stages: ALL_STAGES, position: "bottom", run: openDoctor }],
  tabViews: [{ kind: "doctor", component: DoctorView }],
  commands: [{ id: "doctor.open", title: "Open Doctor (backends and tools)", run: openDoctor }],
});
