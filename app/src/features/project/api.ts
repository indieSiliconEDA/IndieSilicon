// Public API of the project feature. Other features import from here, never from the
// feature's components or store.

import { createStore, useStore } from "../../core/store.ts";
import { api, engineApi } from "../../ipc/index.ts";
import type { MissingTop, ProjectInfo, TreeNode } from "../../ipc/index.ts";

export interface ProjectState {
  info: ProjectInfo | null;
  tree: TreeNode[];
  loading: boolean;
  error: string | null;
}

export const projectStore = createStore<ProjectState>({ info: null, tree: [], loading: false, error: null });

export function useProject(): ProjectState {
  return useStore(projectStore);
}

/** Absolute project root, or null when no project is open. */
export function getProjectRoot(): string | null {
  return projectStore.get().info?.root ?? null;
}

export function useProjectRoot(): string | null {
  return useStore(projectStore, (s) => s.info?.root ?? null);
}

async function load(open: () => Promise<ProjectInfo>): Promise<boolean> {
  projectStore.set((s) => ({ ...s, loading: true, error: null }));
  try {
    const info = await open();
    const tree = await api.projectTree();
    projectStore.set({ info, tree, loading: false, error: null });
    void checkTops();
    return true;
  } catch (e) {
    projectStore.set((s) => ({ ...s, loading: false, error: e instanceof Error ? e.message : String(e) }));
    return false;
  }
}

/** Opens the project containing `dir` (nearest `indie.toml` upwards). */
export function openProjectDir(dir: string): Promise<boolean> {
  return load(() => api.openProject(dir));
}

export function createProject(parent: string, name: string, template: string): Promise<boolean> {
  return load(() => api.newProject(parent, name, template));
}

/** Re-reads the file tree (after files were created outside the editor) and re-checks the top modules. */
export async function refreshTree(): Promise<void> {
  if (!projectStore.get().info) return;
  try {
    const tree = await api.projectTree();
    projectStore.set((s) => ({ ...s, tree, error: null }));
  } catch (e) {
    projectStore.set((s) => ({ ...s, error: e instanceof Error ? e.message : String(e) }));
  }
  await checkTops();
}

/** Top modules named in indie.toml that the sources no longer declare (a renamed module). */
export const missingTopsStore = createStore<MissingTop[]>([]);

export function useMissingTops(): MissingTop[] {
  return useStore(missingTopsStore);
}

export async function checkTops(): Promise<void> {
  try {
    missingTopsStore.set(projectStore.get().info ? await api.missingTops() : []);
  } catch {
    // Only a hint: the run itself reports a wrong top.
  }
}

/** After a project file was saved: indie.toml reloads the project (the runs read it), anything else re-checks the tops. */
export async function afterSave(path: string): Promise<void> {
  const root = getProjectRoot();
  if (root && /(^|[\\/])indie\.toml$/i.test(path)) await openProjectDir(root);
  else await checkTops();
}

/** A path inside the project for the backend: `/`-separated, relative to the root when possible. */
function rel(path: string): string {
  const root = getProjectRoot()?.replace(/\\/g, "/").replace(/\/$/, "");
  const p = path.replace(/\\/g, "/");
  return root && p.toLowerCase().startsWith(`${root.toLowerCase()}/`) ? p.slice(root.length + 1) : p;
}

/** The folder a path is in (`""` is the project root). */
export function parentOf(path: string): string {
  const r = rel(path);
  const i = r.lastIndexOf("/");
  return i < 0 ? "" : r.slice(0, i);
}

const join = (dir: string, name: string): string => (dir ? `${rel(dir)}/${name}` : name);

/** Explorer actions. Each re-reads the tree; errors reject with the backend's message. */
export async function createEntry(dir: string, name: string, folder: boolean): Promise<string> {
  const path = join(dir, name.trim());
  await api.createEntry(path, folder);
  await refreshTree();
  return path;
}

export async function renameEntry(path: string, name: string): Promise<string> {
  const to = join(parentOf(path), name.trim());
  await api.renameEntry(rel(path), to);
  await refreshTree();
  return to;
}

export async function deleteEntry(path: string): Promise<void> {
  await api.deleteEntry(rel(path));
  await refreshTree();
}

/** Makes the module in `path` the design top or the testbench top (writes indie.toml). */
export async function setTopModule(path: string, role: "design" | "testbench", module?: string): Promise<void> {
  const info = await api.setTopModule(rel(path), role, module);
  projectStore.set((s) => ({ ...s, info }));
  await refreshTree();
}

/** Shows the native folder picker, then opens the chosen project. */
export async function pickAndOpenProject(): Promise<boolean> {
  const dir = await api.pickDirectory("Open an IndieSilicon project folder");
  return dir ? openProjectDir(dir) : false;
}

/** Whether the "Open a project in the engine" dialog is open (shown by `OpenEngineDialog`, opened by the `project.openEngine` command). */
export const openEngineStore = createStore<boolean>(false);
export const openEngineDialog = (): void => openEngineStore.set(true);
export const closeEngineDialog = (): void => openEngineStore.set(false);

/** Whether this machine has an engine to browse (a WSL distro); `false` until known and off Windows. */
export async function hasEngineFiles(): Promise<boolean> {
  try {
    return (await engineApi.filesDir()) !== null;
  } catch {
    return false;
  }
}

/**
 * The "Engine files" browser: the native folder picker, started in the engine user's home. Resolves to the chosen folder
 * (a `\\wsl.localhost\<distro>\...` path), null when cancelled, and throws a plain sentence when there is no engine.
 */
export async function browseEngineFiles(): Promise<string | null> {
  const start = await engineApi.filesDir();
  if (!start) throw new Error("No engine was found. Run Set up everything first, or type the folder's \\wsl.localhost path.");
  return engineApi.pickDirectory("Open a project in the engine", start);
}

/** Whether the New Project dialog is open (shown by `NewProjectDialog`, opened by the `project.new` command). */
export const newProjectStore = createStore<boolean>(false);
export const openNewProject = (): void => newProjectStore.set(true);
export const closeNewProject = (): void => newProjectStore.set(false);
