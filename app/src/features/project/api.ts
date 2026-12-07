// Public API of the project feature. Other features import from here, never from the
// feature's components or store.

import { createStore, useStore } from "../../core/store.ts";
import { api } from "../../ipc/index.ts";
import type { ProjectInfo, TreeNode } from "../../ipc/index.ts";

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

/** Re-reads the file tree (after files were created outside the editor). */
export async function refreshTree(): Promise<void> {
  if (!projectStore.get().info) return;
  try {
    const tree = await api.projectTree();
    projectStore.set((s) => ({ ...s, tree, error: null }));
  } catch (e) {
    projectStore.set((s) => ({ ...s, error: e instanceof Error ? e.message : String(e) }));
  }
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
export async function setTopModule(path: string, role: "design" | "testbench"): Promise<void> {
  const info = await api.setTopModule(rel(path), role);
  projectStore.set((s) => ({ ...s, info }));
  await refreshTree();
}

/** Shows the native folder picker, then opens the chosen project. */
export async function pickAndOpenProject(): Promise<boolean> {
  const dir = await api.pickDirectory("Open an IndieSilicon project folder");
  return dir ? openProjectDir(dir) : false;
}

/** Whether the New Project dialog is open (shown by `NewProjectDialog`, opened by the `project.new` command). */
export const newProjectStore = createStore<boolean>(false);
export const openNewProject = (): void => newProjectStore.set(true);
export const closeNewProject = (): void => newProjectStore.set(false);
