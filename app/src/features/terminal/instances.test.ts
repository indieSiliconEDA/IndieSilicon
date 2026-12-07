// `instances.ts` against a mocked xterm.js: a terminal survives being detached and attached
// to a new container, and its callbacks are wired.

import { afterEach, describe, expect, it, vi } from "vitest";

interface FakeTerminalLike {
  element: HTMLElement | null;
  options: Record<string, unknown>;
  opts: Record<string, unknown>;
  disposed: boolean;
  opened: number;
  data?: (d: string) => void;
  resized?: (e: { cols: number; rows: number }) => void;
}

const { created, FakeTerminal } = vi.hoisted(() => {
  const created: FakeTerminalLike[] = [];
  class FakeTerminalImpl implements FakeTerminalLike {
    element: HTMLElement | null = null;
    cols = 80;
    rows = 24;
    options: Record<string, unknown>;
    opts: Record<string, unknown>;
    disposed = false;
    opened = 0;
    data?: (d: string) => void;
    resized?: (e: { cols: number; rows: number }) => void;
    constructor(opts: Record<string, unknown>) {
      this.opts = opts;
      this.options = { ...opts };
      created.push(this);
    }
    loadAddon() {}
    onData(cb: (d: string) => void) {
      this.data = cb;
    }
    onResize(cb: (e: { cols: number; rows: number }) => void) {
      this.resized = cb;
    }
    attachCustomKeyEventHandler() {}
    open(container: HTMLElement) {
      this.opened += 1;
      this.element = document.createElement("div");
      container.appendChild(this.element);
    }
    write() {}
    focus() {}
    dispose() {
      this.disposed = true;
    }
  }
  return { created, FakeTerminal: FakeTerminalImpl };
});

vi.mock("@xterm/xterm", () => ({ Terminal: FakeTerminal }));
vi.mock("@xterm/addon-fit", () => ({ FitAddon: class { fit() {} } }));

import { allTermKeys, attachTerm, disposeTerm, ensureTerm, setTermOptions, terminalKey } from "./instances.ts";

const options = { fontFamily: "Consolas", fontSize: 14, theme: {} };

afterEach(() => {
  for (const k of allTermKeys()) disposeTerm(k);
  created.length = 0;
});

describe("terminal instances", () => {
  it("creates a terminal once per key and wires data and resize", () => {
    const onData = vi.fn();
    const onResize = vi.fn();
    ensureTerm("a", options, { onData, onResize });
    ensureTerm("a", options, { onData, onResize });
    expect(created).toHaveLength(1);
    expect(created[0]!.opts).toMatchObject({ fontFamily: "Consolas", fontSize: 14, scrollback: 5000 });
    created[0]!.data!("x");
    created[0]!.resized!({ cols: 90, rows: 20 });
    expect(onData).toHaveBeenCalledWith("x");
    expect(onResize).toHaveBeenCalledWith(90, 20);
  });

  it("opens once, then moves the same element to a new container", () => {
    ensureTerm("a", options, { onData: vi.fn(), onResize: vi.fn() });
    const one = document.createElement("div");
    const two = document.createElement("div");
    attachTerm("a", one);
    const el = created[0]!.element!;
    expect(el.parentElement).toBe(one);
    attachTerm("a", two);
    expect(created[0]!.opened).toBe(1);
    expect(el.parentElement).toBe(two);
  });

  it("Ctrl+C copies a selection, otherwise goes to the shell; Ctrl+V pastes", () => {
    const writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    let selected = "hello";
    const term = { hasSelection: () => selected !== "", getSelection: () => selected, clearSelection: () => (selected = "") };
    const key = (k: string, more: Partial<KeyboardEvent> = {}) => ({ type: "keydown", key: k, ctrlKey: true, metaKey: false, altKey: false, shiftKey: false, preventDefault: vi.fn(), ...more }) as unknown as KeyboardEvent;
    expect(terminalKey(term, key("c"))).toBe(false);
    expect(writeText).toHaveBeenCalledWith("hello");
    expect(selected).toBe("");
    expect(terminalKey(term, key("c"))).toBe(true); // nothing selected: ^C reaches the program
    expect(terminalKey(term, key("v"))).toBe(false);
    expect(terminalKey(term, key("`"))).toBe(false);
    expect(terminalKey(term, key("a"))).toBe(true);
  });

  it("updates fonts and disposes", () => {
    ensureTerm("a", options, { onData: vi.fn(), onResize: vi.fn() });
    setTermOptions("a", { fontFamily: "Fira Code", fontSize: 20, theme: {} });
    expect(created[0]!.options).toMatchObject({ fontFamily: "Fira Code", fontSize: 20 });
    disposeTerm("a");
    expect(created[0]!.disposed).toBe(true);
    expect(allTermKeys()).toEqual([]);
  });
});
