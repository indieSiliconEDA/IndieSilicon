// The terminal feature against a fake PTY bridge. xterm.js needs a real browser, so
// `instances.ts` is replaced by a recorder; `instances.test` below checks the real module
// against a mocked xterm.

import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { layoutStore } from "../../core/layout.ts";
import { projectStore } from "../project/api.ts";
import {
  adoptProject,
  chooseProfile,
  closeTerminal,
  handleExit,
  handleOutput,
  loadProfiles,
  newTerminal,
  resetTerminalState,
  restartTerminal,
  terminalStore,
  toggleTerminal,
} from "./api.ts";
import { parseExit, parseOutput, parseProfiles, parseSpawned, setPtyBridge } from "./bridge.ts";
import type { PtyBridge } from "./bridge.ts";
import { TerminalPanel } from "./TerminalPanel.tsx";

const written: Record<string, string[]> = {};
const callbacks: Record<string, { onData: (d: string) => void; onResize: (c: number, r: number) => void }> = {};
const disposed: string[] = [];

vi.mock("./instances.ts", () => ({
  ensureTerm: (key: string, _o: unknown, cb: { onData: (d: string) => void; onResize: (c: number, r: number) => void }) => {
    callbacks[key] = cb;
    written[key] = written[key] ?? [];
  },
  writeToTerm: (key: string, data: string) => {
    (written[key] ??= []).push(data);
  },
  attachTerm: vi.fn(),
  fitTerm: vi.fn(),
  focusTerm: vi.fn(),
  setTermOptions: vi.fn(),
  getTermSize: () => ({ cols: 100, rows: 30 }),
  allTermKeys: () => Object.keys(callbacks),
  disposeTerm: (key: string) => {
    disposed.push(key);
    delete callbacks[key];
  },
  hasTerm: () => true,
  terminalTheme: () => ({}),
}));

class FakeObserver {
  observe() {}
  disconnect() {}
  unobserve() {}
}
vi.stubGlobal("ResizeObserver", FakeObserver);

interface Fake extends PtyBridge {
  spawned: Array<{ profile: string; cwd: string | null; cols: number; rows: number }>;
  killed: string[];
  writes: Array<{ id: string; data: string }>;
  resizes: Array<{ id: string; cols: number; rows: number }>;
  release: () => void;
}

function fakeBridge(opts: { delay?: boolean; failSpawn?: string } = {}): Fake {
  let n = 0;
  let gate: () => void = () => undefined;
  const hold = opts.delay ? new Promise<void>((r) => (gate = r)) : Promise.resolve();
  const f: Fake = {
    spawned: [],
    killed: [],
    writes: [],
    resizes: [],
    release: () => gate(),
    profiles: vi.fn(() =>
      Promise.resolve([
        { id: "host", label: "powershell (host)" },
        { id: "wsl:Ubuntu", label: "WSL: Ubuntu" },
      ]),
    ),
    spawn: vi.fn(async (profile, cwd, cols, rows) => {
      f.spawned.push({ profile, cwd, cols, rows });
      await hold;
      if (opts.failSpawn) throw new Error(opts.failSpawn);
      n += 1;
      return { id: `pty-${n}`, title: profile === "host" ? "powershell" : profile.replace("wsl:", "wsl: ") };
    }),
    write: vi.fn((id, data) => (f.writes.push({ id, data }), Promise.resolve())),
    resize: vi.fn((id, cols, rows) => (f.resizes.push({ id, cols, rows }), Promise.resolve())),
    kill: vi.fn((id) => (f.killed.push(id), Promise.resolve())),
    killAll: vi.fn(() => Promise.resolve()),
    onOutput: vi.fn(() => Promise.resolve(() => undefined)),
    onExit: vi.fn(() => Promise.resolve(() => undefined)),
  };
  return f;
}

beforeEach(() => {
  resetTerminalState();
  for (const k of Object.keys(written)) delete written[k];
  disposed.length = 0;
  projectStore.set({ info: { name: "p", root: "C:/proj", top: "t", backends: [] }, tree: [], loading: false, error: null });
  layoutStore.set((s) => ({ ...s, bottomPanel: "output", bottomOpen: true }));
});

afterEach(() => cleanup());

describe("terminal sessions", () => {
  it("opens the host shell in the project root and routes output to the right tab", async () => {
    const bridge = fakeBridge();
    setPtyBridge(bridge);
    const key = await newTerminal();
    expect(bridge.spawned).toEqual([{ profile: "host", cwd: "C:/proj", cols: 100, rows: 30 }]);
    const tab = terminalStore.get().tabs[0]!;
    expect(tab).toMatchObject({ key, sessionId: "pty-1", status: "running", title: "powershell" });

    handleOutput({ id: "pty-1", data: "hello" });
    handleOutput({ id: "pty-99", data: "someone else" });
    expect(written[key]).toEqual(["hello"]);
  });

  it("numbers a second and third tab of the same shell", async () => {
    setPtyBridge(fakeBridge());
    await newTerminal();
    await newTerminal();
    await newTerminal();
    expect(terminalStore.get().tabs.map((t) => t.title)).toEqual(["powershell", "powershell 2", "powershell 3"]);
  });

  it("opens a WSL terminal from the profile", async () => {
    const bridge = fakeBridge();
    setPtyBridge(bridge);
    await newTerminal("wsl:Ubuntu");
    expect(bridge.spawned[0]).toMatchObject({ profile: "wsl:Ubuntu", cwd: "C:/proj" });
    expect(terminalStore.get().tabs[0]!.title).toBe("wsl: Ubuntu");
  });

  it("opens a shell inside the engine for a project that lives in it, unless another distro was chosen", async () => {
    const bridge = fakeBridge();
    bridge.profiles = vi.fn(() =>
      Promise.resolve([
        { id: "host", label: "powershell (host)" },
        { id: "wsl:indie-engine-1", label: "WSL: indie-engine-1" },
        { id: "wsl:Ubuntu", label: "WSL: Ubuntu" },
      ]),
    );
    setPtyBridge(bridge);
    await loadProfiles();
    const root = "\\\\wsl.localhost\\indie-engine-1\\home\\indie\\reflex-s1";
    projectStore.set({
      info: { name: "reflex", root, top: "t", backends: [], engine: { distro: "indie-engine-1", path: "/home/indie/reflex-s1" } },
      tree: [],
      loading: false,
      error: null,
    });
    await newTerminal(); // the picker still says host
    expect(bridge.spawned[0]).toMatchObject({ profile: "wsl:indie-engine-1", cwd: root });
    chooseProfile("wsl:Ubuntu");
    await newTerminal(); // an explicit WSL choice is kept
    expect(bridge.spawned[1]!.profile).toBe("wsl:Ubuntu");
    // A project on a Windows drive keeps the host shell.
    chooseProfile("host");
    projectStore.set({ info: { name: "p", root: "C:/proj", top: "t", backends: [] }, tree: [], loading: false, error: null });
    await newTerminal();
    expect(bridge.spawned[2]!.profile).toBe("host");
  });

  it("replaces an untouched shell that started before the project opened, and leaves a used one alone", async () => {
    const bridge = fakeBridge();
    setPtyBridge(bridge);
    projectStore.set({ info: null, tree: [], loading: false, error: null });
    const first = await newTerminal(); // the panel's first shell, no project open
    expect(terminalStore.get().tabs[0]!.cwd).toBeNull();
    projectStore.set({ info: { name: "p", root: "C:/proj", top: "t", backends: [] }, tree: [], loading: false, error: null });
    await adoptProject();
    expect(terminalStore.get().tabs.map((t) => t.cwd)).toEqual(["C:/proj"]);
    expect(bridge.killed).toEqual(["pty-1"]);
    expect(terminalStore.get().tabs[0]!.key).not.toBe(first);
    // A shell the person already typed into is theirs.
    callbacks[terminalStore.get().tabs[0]!.key]!.onData("ls\r");
    projectStore.set({ info: null, tree: [], loading: false, error: null });
    resetTerminalState();
    await newTerminal();
    callbacks[terminalStore.get().tabs[0]!.key]!.onData("x");
    projectStore.set({ info: { name: "p", root: "C:/proj", top: "t", backends: [] }, tree: [], loading: false, error: null });
    await adoptProject();
    expect(terminalStore.get().tabs).toHaveLength(1);
    expect(bridge.killed).toEqual(["pty-1"]);
  });

  it("keeps output that arrives before the session id is known", async () => {
    const bridge = fakeBridge({ delay: true });
    setPtyBridge(bridge);
    const opening = newTerminal();
    // The shell already printed (and asked the cursor position) while spawn was still returning.
    handleOutput({ id: "pty-1", data: "\u001b[6n" });
    handleOutput({ id: "pty-1", data: "PS C:\\proj> " });
    bridge.release();
    const key = await opening;
    expect(written[key]).toEqual(["\u001b[6n", "PS C:\\proj> "]);
  });

  it("sends keystrokes and size changes to the session", async () => {
    const bridge = fakeBridge();
    setPtyBridge(bridge);
    const key = await newTerminal();
    callbacks[key]!.onData("ls\r");
    callbacks[key]!.onResize(120, 40);
    expect(bridge.writes).toEqual([{ id: "pty-1", data: "ls\r" }]);
    expect(bridge.resizes).toContainEqual({ id: "pty-1", cols: 120, rows: 40 });
  });

  it("marks an ended process and restarts it with the same profile", async () => {
    const bridge = fakeBridge();
    setPtyBridge(bridge);
    const key = await newTerminal("wsl:Ubuntu");
    handleExit({ id: "pty-1", code: 3 });
    expect(terminalStore.get().tabs[0]).toMatchObject({ status: "exited", exitCode: 3 });
    expect(written[key]!.join("")).toContain("process exited with code 3");

    await restartTerminal(key);
    const tabs = terminalStore.get().tabs;
    expect(tabs).toHaveLength(1);
    expect(tabs[0]).toMatchObject({ profile: "wsl:Ubuntu", status: "running", sessionId: "pty-2" });
    expect(disposed).toContain(key);
  });

  it("closing a tab kills its session, drops late events and picks a neighbour", async () => {
    const bridge = fakeBridge();
    setPtyBridge(bridge);
    const a = await newTerminal();
    const b = await newTerminal();
    expect(terminalStore.get().activeKey).toBe(b);
    closeTerminal(b);
    expect(bridge.killed).toEqual(["pty-2"]);
    expect(terminalStore.get().activeKey).toBe(a);
    handleOutput({ id: "pty-2", data: "late" });
    handleExit({ id: "pty-2", code: 1 });
    expect(terminalStore.get().tabs.map((t) => t.key)).toEqual([a]);
    expect(written[a]).toEqual([]);
  });

  it("kills a session that finished starting after its tab was closed", async () => {
    const bridge = fakeBridge({ delay: true });
    setPtyBridge(bridge);
    const opening = newTerminal();
    closeTerminal(terminalStore.get().tabs[0]!.key);
    bridge.release();
    await opening;
    expect(bridge.killed).toEqual(["pty-1"]);
    expect(terminalStore.get().tabs).toEqual([]);
  });

  it("shows why a terminal could not start", async () => {
    setPtyBridge(fakeBridge({ failSpawn: "cannot start the shell: not found" }));
    const key = await newTerminal();
    expect(terminalStore.get().tabs[0]).toMatchObject({ status: "failed", error: "cannot start the shell: not found" });
    expect(written[key]!.join("")).toContain("not found");
  });
});

describe("terminal panel", () => {
  it("opens one terminal on first show and offers the profiles", async () => {
    const bridge = fakeBridge();
    setPtyBridge(bridge);
    render(<TerminalPanel />);
    await waitFor(() => expect(terminalStore.get().tabs).toHaveLength(1));
    expect(screen.getByRole("tab", { name: /powershell/ })).toBeTruthy();
    const picker = screen.getByLabelText("Terminal profile") as HTMLSelectElement;
    await waitFor(() => expect(Array.from(picker.options).map((o) => o.value)).toEqual(["host", "wsl:Ubuntu"]));

    // Picking a shell opens a terminal with it at once.
    fireEvent.change(picker, { target: { value: "wsl:Ubuntu" } });
    await waitFor(() => expect(terminalStore.get().tabs).toHaveLength(2));
    expect(bridge.spawned.map((s) => s.profile)).toEqual(["host", "wsl:Ubuntu"]);
    expect(screen.getAllByRole("tab")).toHaveLength(2);
  });

  it("switching tabs shows only the selected terminal; closing removes it", async () => {
    setPtyBridge(fakeBridge());
    render(<TerminalPanel />);
    await waitFor(() => expect(terminalStore.get().tabs).toHaveLength(1));
    fireEvent.click(screen.getByRole("button", { name: "New terminal" }));
    await waitFor(() => expect(terminalStore.get().tabs).toHaveLength(2));
    const [first, second] = terminalStore.get().tabs.map((t) => t.key);
    expect(screen.getByTestId(`terminal-view-${first}`).hidden).toBe(true);
    expect(screen.getByTestId(`terminal-view-${second}`).hidden).toBe(false);

    fireEvent.click(screen.getAllByRole("tab")[0]!);
    expect(screen.getByTestId(`terminal-view-${first}`).hidden).toBe(false);
    expect(screen.getByTestId(`terminal-view-${second}`).hidden).toBe(true);

    fireEvent.click(screen.getAllByRole("button", { name: /^Close/ })[0]!);
    await waitFor(() => expect(screen.getAllByRole("tab")).toHaveLength(1));
  });

  it("offers Restart when the process ended", async () => {
    const bridge = fakeBridge();
    setPtyBridge(bridge);
    render(<TerminalPanel />);
    await waitFor(() => expect(terminalStore.get().tabs[0]?.status).toBe("running"));
    act(() => handleExit({ id: "pty-1", code: 0 }));
    expect(screen.getByRole("status").textContent).toMatch(/process ended/);
    fireEvent.click(screen.getByRole("button", { name: "Restart" }));
    await waitFor(() => expect(terminalStore.get().tabs[0]?.sessionId).toBe("pty-2"));
  });

  it("remounting the panel keeps the sessions (switching bottom tabs does not kill shells)", async () => {
    const bridge = fakeBridge();
    setPtyBridge(bridge);
    const first = render(<TerminalPanel />);
    await waitFor(() => expect(terminalStore.get().tabs).toHaveLength(1));
    first.unmount();
    render(<TerminalPanel />);
    expect(terminalStore.get().tabs).toHaveLength(1);
    expect(bridge.spawned).toHaveLength(1);
    expect(bridge.killed).toEqual([]);
  });
});

describe("toggling", () => {
  it("shows the terminal, then hides the panel when it is already showing", () => {
    toggleTerminal();
    expect(layoutStore.get()).toMatchObject({ bottomPanel: "terminal", bottomOpen: true });
    toggleTerminal();
    expect(layoutStore.get().bottomOpen).toBe(false);
    toggleTerminal();
    expect(layoutStore.get()).toMatchObject({ bottomPanel: "terminal", bottomOpen: true });
  });
});

describe("what Rust sends", () => {
  it("validates profiles, sessions and events", () => {
    expect(parseProfiles([{ id: "host", label: "pwsh" }])).toEqual([{ id: "host", label: "pwsh" }]);
    expect(parseSpawned({ id: "pty-1", title: "t" })).toEqual({ id: "pty-1", title: "t" });
    expect(parseOutput({ id: "pty-1", data: "x" })).toEqual({ id: "pty-1", data: "x" });
    expect(parseExit({ id: "pty-1", code: 2 })).toEqual({ id: "pty-1", code: 2 });
    expect(parseExit({ id: "pty-1", code: null })).toEqual({ id: "pty-1", code: null });
    expect(() => parseProfiles({})).toThrow();
    expect(() => parseOutput({ id: 1, data: "x" })).toThrow(/id/);
    expect(() => parseExit({ id: "a", code: "0" })).toThrow(/code/);
  });
});
