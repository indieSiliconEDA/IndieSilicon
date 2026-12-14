import { icons } from "../../ui/index.ts";
import { registerFeature } from "../../core/registry.ts";
import { inTauri } from "../../ipc/index.ts";
import { watchManifest } from "./manifestWatch.ts";
import { openEngineDialog, openNewProject, pickAndOpenProject, refreshTree } from "./api.ts";
import { OpenEngineDialog } from "./OpenEngineDialog.tsx";
import { NewProjectDialog } from "./NewProjectForm.tsx";
import { ProjectSideBar } from "./ProjectTree.tsx";
import { BackendsStatus, ProjectStatus } from "./StatusItems.tsx";

registerFeature({
  id: "project",
  activities: [{ id: "project", label: "Explorer", icon: <icons.FolderOpen size={22} />, order: 10, stages: ["design"], view: ProjectSideBar }],
  statusItems: [
    { id: "project.name", side: "left", order: 10, component: ProjectStatus },
    { id: "project.backends", side: "left", order: 20, component: BackendsStatus },
    // Renders nothing in the bar: the dialog is a portal. This is how the feature mounts its overlay.
    { id: "project.newDialog", side: "left", order: 90, component: NewProjectDialog },
    { id: "project.openEngineDialog", side: "left", order: 91, component: OpenEngineDialog },
  ],
  commands: [
    { id: "project.new", title: "New project", run: openNewProject },
    { id: "project.open", title: "Open project folder", run: () => void pickAndOpenProject() },
    { id: "project.openEngine", title: "Open a project in the engine", run: openEngineDialog },
    { id: "project.refresh", title: "Refresh file tree", run: () => refreshTree() },
  ],
  // indie.toml changed by the terminal or another program: everything that reads it is refreshed.
  init: () => (inTauri() ? watchManifest() : undefined),
});
