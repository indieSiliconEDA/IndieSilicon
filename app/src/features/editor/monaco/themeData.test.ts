/// <reference types="node" />
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { contrast, tokenSet } from "../../../ui/tokens.ts";
import type { Mode as TokenMode } from "../../../ui/tokens.ts";
import { buildMonacoTheme, EDITOR_BG, SYNTAX, SYNTAX_TOKENS } from "./themeData.ts";

// Read from disk: Vitest blanks CSS imports.
const css = readFileSync("src/styles/theme.css", "utf8");

/** Mix `fg` over `bg` with an alpha given as two hex digits. */
function over(fg: string, bg: string, alpha: string): string {
  const a = parseInt(alpha, 16) / 255;
  const ch = (s: string, i: number) => parseInt(s.slice(1 + i * 2, 3 + i * 2), 16);
  return "#" + [0, 1, 2].map((i) => Math.round(ch(fg, i) * a + ch(bg, i) * (1 - a)).toString(16).padStart(2, "0")).join("");
}

describe.each<TokenMode>(["dark", "light"])("Monaco %s theme", (mode) => {
  const tokens = tokenSet(css, mode);
  const theme = buildMonacoTheme(tokens, mode);
  const bg = tokens[EDITOR_BG]!;

  it("uses the editor surface as its background", () => {
    expect(theme.colors["editor.background"]).toBe(bg);
    expect(theme.colors["editorGutter.background"]).toBe(bg);
    expect(theme.base).toBe(mode === "dark" ? "vs-dark" : "vs");
  });

  it("draws the cursor and the bracket match in teal", () => {
    expect(theme.colors["editorCursor.foreground"]).toBe(tokens["--teal"]);
    expect(theme.colors["editorBracketMatch.border"]).toBe(tokens["--teal"]);
  });

  it.each(Object.keys(SYNTAX))("syntax token '%s' is at least 4.5:1 on the editor background", (name) => {
    const rule = theme.rules.find((r) => r.token === name)!;
    expect(contrast("#" + rule.foreground, bg)).toBeGreaterThanOrEqual(4.5);
  });

  it("takes syntax colours only from the proven token list", () => {
    for (const s of Object.values(SYNTAX)) expect(SYNTAX_TOKENS).toContain(s.token);
  });

  it("line numbers and the active line number are readable", () => {
    expect(contrast(theme.colors["editorLineNumber.foreground"]!, bg)).toBeGreaterThanOrEqual(4.5);
    expect(contrast(theme.colors["editorLineNumber.activeForeground"]!, bg)).toBeGreaterThanOrEqual(4.5);
  });

  it("keeps text readable on the current-line and selection backgrounds", () => {
    const fg = tokens["--fg"]!;
    expect(contrast(fg, theme.colors["editor.lineHighlightBackground"]!)).toBeGreaterThanOrEqual(4.5);
    const sel = over(tokens["--teal"]!, bg, theme.colors["editor.selectionBackground"]!.slice(7));
    expect(contrast(fg, sel)).toBeGreaterThanOrEqual(4.5);
  });

  it("keeps changed text in the diff view readable", () => {
    for (const [fgName, bgName] of [["--state-ok", "editor.background"], ["--state-error", "editor.background"]] as const) {
      expect(contrast(tokens[fgName]!, theme.colors[bgName]!)).toBeGreaterThanOrEqual(4.5);
    }
    const added = over(tokens["--state-ok"]!, tokens["--state-ok-bg"]!, theme.colors["diffEditor.insertedTextBackground"]!.slice(7));
    expect(contrast(tokens["--fg"]!, added)).toBeGreaterThanOrEqual(4.5);
    const removed = over(tokens["--state-error"]!, tokens["--state-error-bg"]!, theme.colors["diffEditor.removedTextBackground"]!.slice(7));
    expect(contrast(tokens["--fg"]!, removed)).toBeGreaterThanOrEqual(4.5);
  });

  it("rejects a token that is not a plain colour", () => {
    expect(() => buildMonacoTheme({ ...tokens, "--teal": "red" }, mode)).toThrow(/--teal/);
  });
});

// Pairs the U5b panels use that ui/tokens.test.ts does not list.
describe.each<TokenMode>(["dark", "light"])("U5b extra pairs (%s)", (mode) => {
  const t = tokenSet(css, mode);
  it.each([
    ["--fg-muted", "--teal-bg"],
    ["--fg", "--surface-3"],
    ["--state-error", "--surface-0"],
  ])("%s on %s is at least 4.5:1", (fg, bg) => {
    expect(contrast(t[fg]!, t[bg]!)).toBeGreaterThanOrEqual(4.5);
  });
});
