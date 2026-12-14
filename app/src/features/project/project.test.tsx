// New Project ends with the top module open in the editor and the Design stage in front.

import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { currentStage, setStage } from "../../core/layout.ts";
import { tabsStore } from "../../core/tabs.ts";
import { setApi, setEngineApi } from "../../ipc/index.ts";
import type { EngineApi } from "../../ipc/index.ts";
import type { IndieApi, TreeNode } from "../../ipc/index.ts";
import { NewProjectDialog } from "./NewProjectForm.tsx";
import { OpenEngineDialog } from "./OpenEngineDialog.tsx";
import { ProjectSideBar } from "./ProjectTree.tsx";
import { BackendsStatus, ProjectStatus } from "./StatusItems.tsx";
import { missingTopsStore, newProjectStore, openEngineDialog, openEngineStore, openNewProject, projectStore } from "./api.ts";

const ROOT = "C:/work/my_counter";
const file = (path: string): TreeNode => ({ name: path.split("/").pop()!, path: `${ROOT}/${path}`, kind: "file" });
const TREE: TreeNode[] = [
  { name: "rtl", path: `${ROOT}/rtl`, kind: "dir", children: [file("rtl/adder.v"), file("rtl/counter.v")] },
  { name: "tb", path: `${ROOT}/tb`, kind: "dir", children: [file("tb/tb_counter.v")] },
];

afterEach(() => {
  cleanup();
  newProjectStore.set(false);
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
});

describe("New Project", () => {
  it("opens the top module's file and switches to the Design stage", async () => {
    setStage("verify");
    tabsStore.set({ tabs: [{ id: "home", kind: "home", title: "Home" }], activeId: "home", dirty: {} });
    setApi({
      listTemplates: () => Promise.resolve([{ name: "counter", description: "a counter" }]),
      pickDirectory: () => Promise.resolve("C:/work"),
      newProject: () => Promise.resolve({ name: "my_counter", root: ROOT, top: "counter", backends: [] }),
      projectTree: () => Promise.resolve(TREE),
      readFile: () => Promise.resolve("module counter; endmodule"),
    } as unknown as IndieApi);
    render(<NewProjectDialog />);
    act(() => openNewProject());
    const go = (await screen.findByRole("button", { name: "Choose folder and create" })) as HTMLButtonElement;
    expect(go.disabled).toBe(true); // no default name
    fireEvent.change(screen.getByLabelText("Project name"), { target: { value: "my_counter" } });
    fireEvent.click(go);
    await waitFor(() => expect(tabsStore.get().activeId).toMatch(/counter\.v/i));
    expect(tabsStore.get().tabs.map((t) => t.id)).toContain("home");
    expect(tabsStore.get().tabs.find((t) => t.kind === "file")?.title).toBe("counter.v");
    expect(currentStage()).toBe("design");
    expect(projectStore.get().info?.top).toBe("counter");
  });
});

describe("backend status items", () => {
  it("a missing optional backend (Docker) is not shown; a missing required one is an error", () => {
    projectStore.set({
      info: { name: "p", root: ROOT, top: "counter", backends: [{ label: "native", available: false }, { label: "docker", available: false }] },
      tree: [],
      loading: false,
      error: null,
    });
    const { container } = render(<BackendsStatus />);
    expect(container.textContent).not.toMatch(/docker/);
    expect(screen.getByText("native unavailable").className).toContain("sb-item--error");
    expect(container.textContent).not.toMatch(/tapeout|manufactur/i);
  });
});

describe("Explorer right-click menu", () => {
  const INFO = { name: "my_counter", root: ROOT, top: "counter", backends: [], has_sim: true, has_tests: false, sim_top: "tb_counter" };
  function setup() {
    const fake = {
      projectTree: vi.fn(() => Promise.resolve(TREE)),
      readFile: vi.fn(() => Promise.resolve("")),
      createEntry: vi.fn(() => Promise.resolve()),
      renameEntry: vi.fn(() => Promise.resolve()),
      deleteEntry: vi.fn(() => Promise.resolve()),
      setTopModule: vi.fn(() => Promise.resolve({ ...INFO, top: "adder" })),
    };
    setApi(fake as unknown as IndieApi);
    projectStore.set({ info: INFO, tree: TREE, loading: false, error: null });
    render(<ProjectSideBar />);
    fireEvent.click(screen.getByRole("button", { name: "rtl" }));
    return fake;
  }

  it("renames, deletes and sets the tops with project-relative paths, and shows what runs", async () => {
    const fake = setup();
    expect(screen.getByText(/Design top:/).textContent).toMatch(/counter.*Testbench: tb_counter/);

    fireEvent.contextMenu(screen.getByRole("button", { name: "adder.v" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Rename..." }));
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "alu.v" } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Rename" })));
    expect(fake.renameEntry).toHaveBeenCalledWith("rtl/adder.v", "rtl/alu.v");

    fireEvent.contextMenu(screen.getByRole("button", { name: "adder.v" }));
    await act(async () => fireEvent.click(screen.getByRole("menuitem", { name: "Set as design top module" })));
    expect(fake.setTopModule).toHaveBeenCalledWith("rtl/adder.v", "design", undefined);
    expect(projectStore.get().info?.top).toBe("adder");

    fireEvent.contextMenu(screen.getByRole("button", { name: "adder.v" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Delete..." }));
    expect(screen.getByText(/cannot be undone/)).toBeTruthy();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Delete" })));
    expect(fake.deleteEntry).toHaveBeenCalledWith("rtl/adder.v");
  });

  it("a renamed testbench module is reported and one click sets the module it is called now", async () => {
    const fake = setup();
    expect(screen.queryByText(/is not declared/)).toBeNull();
    act(() => missingTopsStore.set([{ role: "testbench", name: "tb_top", found: [{ module: "tb_edgedetect", path: "tb/tb_edgedetect.v" }] }]));
    expect(screen.getByText('The testbench top "tb_top" is not declared in any testbench file.')).toBeTruthy();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Use tb_edgedetect" })));
    expect(fake.setTopModule).toHaveBeenCalledWith("tb/tb_edgedetect.v", "testbench", "tb_edgedetect");
    act(() => missingTopsStore.set([]));
  });

  it("a new file goes in the folder that was right-clicked; a folder has no top-module items", async () => {
    const fake = setup();
    fireEvent.contextMenu(screen.getByRole("button", { name: "rtl" }));
    expect(screen.queryByRole("menuitem", { name: /top module/ })).toBeNull();
    fireEvent.click(screen.getByRole("menuitem", { name: "New file..." }));
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "alu.v" } });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Create" })));
    expect(fake.createEntry).toHaveBeenCalledWith("rtl/alu.v", false);
  });
});

// ---- projects stored inside the engine (WSL) --------------------------------------------------

const ENGINE_ROOT = "\\\\wsl.localhost\\indie-engine-1\\home\\indie\\reflex-s1";
const ENGINE_INFO = { name: "reflex", root: ENGINE_ROOT, top: "tt_um_reflex", backends: [{ label: "wsl:indie-engine-1", available: true }], engine: { distro: "indie-engine-1", path: "/home/indie/reflex-s1" } };

describe("a project inside the engine", () => {
  it("shows the distro and the Linux path in the Explorer header and the status bar", () => {
    projectStore.set({ info: ENGINE_INFO, tree: [], loading: false, error: null });
    const { container } = render(<ProjectSideBar />);
    expect(container.querySelector(".pv__where")?.textContent).toBe("/home/indie/reflex-s1 (indie-engine-1)");
    cleanup();
    render(<ProjectStatus />);
    expect(screen.getByText(/\/home\/indie\/reflex-s1 \(indie-engine-1\)/)).toBeTruthy();
  });

  it("a project on a Windows drive shows no engine line", () => {
    projectStore.set({ info: { name: "p", root: ROOT, top: "t", backends: [] }, tree: [], loading: false, error: null });
    const { container } = render(<ProjectSideBar />);
    expect(container.querySelector(".pv__where")).toBeNull();
  });
});

describe("Open a project in the engine", () => {
  const engine = (over: Partial<EngineApi> = {}): EngineApi => ({
    filesDir: () => Promise.resolve("\\\\wsl.localhost\\indie-engine-1\\home\\indie"),
    pickDirectory: () => Promise.resolve(ENGINE_ROOT),
    ...over,
  });
  afterEach(() => openEngineStore.set(false));

  it("opens a typed Linux path as typed (the backend maps it) and closes", async () => {
    setEngineApi(engine());
    const openProject = vi.fn(() => Promise.resolve(ENGINE_INFO));
    setApi({ openProject, projectTree: () => Promise.resolve([]) } as unknown as IndieApi);
    render(<OpenEngineDialog />);
    act(() => openEngineDialog());
    fireEvent.change(await screen.findByLabelText("Project folder"), { target: { value: " /home/indie/reflex-s1 " } });
    fireEvent.click(screen.getByRole("button", { name: "Open" }));
    await waitFor(() => expect(openEngineStore.get()).toBe(false));
    expect(openProject).toHaveBeenCalledWith("/home/indie/reflex-s1");
    expect(projectStore.get().info?.engine?.path).toBe("/home/indie/reflex-s1");
  });

  it("Browse engine files starts the picker in the engine home and fills the field", async () => {
    const pickDirectory = vi.fn(() => Promise.resolve(ENGINE_ROOT));
    setEngineApi(engine({ pickDirectory }));
    render(<OpenEngineDialog />);
    act(() => openEngineDialog());
    fireEvent.click(await screen.findByRole("button", { name: "Browse engine files..." }));
    await waitFor(() => expect((screen.getByLabelText("Project folder") as HTMLInputElement).value).toBe(ENGINE_ROOT));
    expect(pickDirectory).toHaveBeenCalledWith("Open a project in the engine", "\\\\wsl.localhost\\indie-engine-1\\home\\indie");
  });

  it("says what to do when there is no engine, and shows why a folder could not be opened", async () => {
    setEngineApi(engine({ filesDir: () => Promise.resolve(null) }));
    setApi({ openProject: () => Promise.reject(new Error("no indie.toml found")) } as unknown as IndieApi);
    render(<OpenEngineDialog />);
    act(() => openEngineDialog());
    fireEvent.click(await screen.findByRole("button", { name: "Browse engine files..." }));
    expect(await screen.findByText(/No engine was found/)).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Project folder"), { target: { value: "/home/x" } });
    fireEvent.click(screen.getByRole("button", { name: "Open" }));
    expect(await screen.findByText(/no indie\.toml found/)).toBeTruthy();
    expect(openEngineStore.get()).toBe(true);
  });
});
