// New Project ends with the top module open in the editor and the Design stage in front.

import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { currentStage, setStage } from "../../core/layout.ts";
import { tabsStore } from "../../core/tabs.ts";
import { setApi } from "../../ipc/index.ts";
import type { IndieApi, TreeNode } from "../../ipc/index.ts";
import { NewProjectDialog } from "./NewProjectForm.tsx";
import { BackendsStatus } from "./StatusItems.tsx";
import { newProjectStore, openNewProject, projectStore } from "./api.ts";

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
