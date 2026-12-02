// Defines and selects the Monaco themes `indie-dark` and `indie-light`. The colours are read from the CSS custom
// properties of <html> (styles/theme.css), so Monaco follows the tokens. `core/theme.ts` sets `data-theme` before
// React re-renders, so the computed values already belong to the mode being applied.

import { buildMonacoTheme, SYNTAX_TOKENS } from "./themeData.ts";
import type { Mode, Tokens } from "./themeData.ts";
import { monaco } from "./setup.ts";

const NAMES = [
  ...SYNTAX_TOKENS,
  "--surface-0",
  "--surface-1",
  "--surface-2",
  "--line",
  "--line-strong",
  "--teal-bg",
  "--focus",
  "--state-ok-bg",
  "--state-error-bg",
];

/** Theme id for a mode. */
export const monacoThemeName = (mode: Mode): string => `indie-${mode}`;

function readTokens(): Tokens {
  const style = getComputedStyle(document.documentElement);
  return Object.fromEntries(NAMES.map((n) => [n, style.getPropertyValue(n).trim()]));
}

/** Defines the theme of `mode` from the current tokens and makes it the active one. */
export function applyMonacoTheme(mode: Mode): void {
  const name = monacoThemeName(mode);
  try {
    monaco.editor.defineTheme(name, buildMonacoTheme(readTokens(), mode));
    monaco.editor.setTheme(name);
  } catch {
    // Tokens not available (no stylesheet): fall back to Monaco's own theme of that mode.
    monaco.editor.setTheme(mode === "dark" ? "vs-dark" : "vs");
  }
}
