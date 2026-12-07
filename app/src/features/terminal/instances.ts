// The xterm.js objects, one per terminal tab. They live here (not in the React component) so a
// terminal keeps its scrollback and keeps receiving output while the bottom panel shows
// another tab or is hidden: the component only attaches the terminal's element to its own
// container when it is mounted.

import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import type { ITheme } from "@xterm/xterm";

export interface TermOptions {
  fontFamily: string;
  fontSize: number;
  theme: ITheme;
}

export interface TermCallbacks {
  /** What the person typed (and xterm's own replies to the shell), to send to the PTY. */
  onData: (data: string) => void;
  /** Cols and rows changed after a fit. */
  onResize: (cols: number, rows: number) => void;
}

interface Instance {
  term: Terminal;
  fit: FitAddon;
  opened: boolean;
}

const instances = new Map<string, Instance>();

export function hasTerm(key: string): boolean {
  return instances.has(key);
}

/**
 * Keys the terminal does not pass to the shell (false = not handled by xterm):
 * - the app's shortcuts (terminal toggle, settings);
 * - Ctrl+C with text selected copies it, as in Windows Terminal (no selection: Ctrl+C stops the program);
 * - Ctrl+V and Ctrl+Shift+C/V: the browser pastes, which xterm sends to the shell.
 */
export function terminalKey(term: Pick<Terminal, "hasSelection" | "getSelection" | "clearSelection">, e: KeyboardEvent): boolean {
  if (e.type !== "keydown" || !(e.ctrlKey || e.metaKey) || e.altKey) return true;
  const key = e.key.toLowerCase();
  if (key === "`" || key === "~" || key === ",") return false;
  if (key === "c" && (e.shiftKey || term.hasSelection())) {
    if (term.hasSelection()) void navigator.clipboard?.writeText(term.getSelection()).catch(() => undefined);
    term.clearSelection();
    e.preventDefault();
    return false;
  }
  if (key === "v") return false;
  return true;
}

/** Creates the terminal for `key` (or returns the existing one). */
export function ensureTerm(key: string, options: TermOptions, callbacks: TermCallbacks): void {
  if (instances.has(key)) return;
  const term = new Terminal({
    cursorBlink: true,
    scrollback: 5000,
    fontFamily: options.fontFamily,
    fontSize: options.fontSize,
    theme: options.theme,
  });
  const fit = new FitAddon();
  term.loadAddon(fit);
  term.attachCustomKeyEventHandler((e) => terminalKey(term, e));
  term.onData(callbacks.onData);
  term.onResize((e) => callbacks.onResize(e.cols, e.rows));
  instances.set(key, { term, fit, opened: false });
}

export function writeToTerm(key: string, data: string): void {
  instances.get(key)?.term.write(data);
}

/** Shows the terminal in `container` (first time: opens it; later: moves its element there). */
export function attachTerm(key: string, container: HTMLElement): void {
  const i = instances.get(key);
  if (!i) return;
  if (!i.opened) {
    i.term.open(container);
    i.opened = true;
  } else if (i.term.element && i.term.element.parentElement !== container) {
    container.appendChild(i.term.element);
  }
  fitTerm(key);
}

/** Fits the terminal to its container. A hidden container (0 size) is ignored. */
export function fitTerm(key: string): void {
  const i = instances.get(key);
  const el = i?.term.element?.parentElement;
  if (!i || !el || el.clientWidth === 0 || el.clientHeight === 0) return;
  try {
    i.fit.fit();
  } catch {
    /* not laid out yet */
  }
}

export function focusTerm(key: string): void {
  instances.get(key)?.term.focus();
}

export function setTermOptions(key: string, options: TermOptions): void {
  const i = instances.get(key);
  if (!i) return;
  i.term.options.fontFamily = options.fontFamily;
  i.term.options.fontSize = options.fontSize;
  i.term.options.theme = options.theme;
  fitTerm(key);
}

export function getTermSize(key: string): { cols: number; rows: number } | null {
  const t = instances.get(key)?.term;
  return t ? { cols: t.cols, rows: t.rows } : null;
}

export function allTermKeys(): string[] {
  return [...instances.keys()];
}

export function disposeTerm(key: string): void {
  const i = instances.get(key);
  if (!i) return;
  instances.delete(key);
  i.term.dispose();
}

/** The xterm colours for the current app theme, read from the CSS variables. */
export function terminalTheme(): ITheme {
  const css = getComputedStyle(document.documentElement);
  const v = (name: string, fallback: string) => css.getPropertyValue(name).trim() || fallback;
  return {
    background: v("--surface-0", "#0b0f12"),
    foreground: v("--fg", "#e6edf1"),
    cursor: v("--teal-strong", "#5eead4"),
    cursorAccent: v("--surface-0", "#0b0f12"),
    selectionBackground: v("--teal-bg", "#0f3330"),
  };
}
