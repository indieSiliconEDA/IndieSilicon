// The Monaco themes, built from the design tokens (styles/theme.css). Pure data, no Monaco import, so a test
// can check the contrast of every colour against the editor background. Syntax colours come only from token
// pairs that ui/tokens.test.ts already proves at 4.5:1 on all surfaces, so they hold on the editor background too.

export type Mode = "dark" | "light";
export type Tokens = Record<string, string>;

/** Editor background: the viewer surface. */
export const EDITOR_BG = "--surface-0";

/** Token names a syntax colour may use (each is proven >= 4.5:1 on every surface). */
export const SYNTAX_TOKENS = ["--fg", "--fg-muted", "--fg-subtle", "--teal", "--teal-strong", "--state-ok", "--state-warn", "--state-error", "--state-info", "--state-learning"] as const;

/** Monarch token name (Verilog and SystemVerilog) to the token that colours it. */
export const SYNTAX: Record<string, { token: (typeof SYNTAX_TOKENS)[number]; fontStyle?: string }> = {
  "": { token: "--fg" },
  identifier: { token: "--fg" },
  keyword: { token: "--teal-strong" },
  "keyword.directive": { token: "--state-learning" },
  predefined: { token: "--state-info" },
  number: { token: "--state-warn" },
  string: { token: "--state-ok" },
  comment: { token: "--fg-subtle", fontStyle: "italic" },
  operator: { token: "--fg-muted" },
  delimiter: { token: "--fg-muted" },
  type: { token: "--state-info" },
};

export interface MonacoThemeData {
  base: "vs" | "vs-dark";
  inherit: boolean;
  rules: { token: string; foreground: string; fontStyle?: string }[];
  colors: Record<string, string>;
}

const hex = (tokens: Tokens, name: string): string => {
  const v = tokens[name];
  if (!v || !/^#[0-9a-f]{6}$/i.test(v)) throw new Error(`token ${name} is not a #rrggbb colour: '${v}'`);
  return v;
};

/** Monaco wants `rrggbb` for rules and `#rrggbb[aa]` for colors. */
export function buildMonacoTheme(tokens: Tokens, mode: Mode): MonacoThemeData {
  const c = (name: string, alpha = ""): string => hex(tokens, name) + alpha;
  const bg = c(EDITOR_BG);
  return {
    base: mode === "dark" ? "vs-dark" : "vs",
    inherit: true,
    rules: Object.entries(SYNTAX).map(([token, s]) => ({
      token,
      foreground: hex(tokens, s.token).slice(1),
      ...(s.fontStyle ? { fontStyle: s.fontStyle } : {}),
    })),
    colors: {
      "editor.background": bg,
      "editor.foreground": c("--fg"),
      "editorGutter.background": bg,
      "editorLineNumber.foreground": c("--fg-subtle"),
      "editorLineNumber.activeForeground": c("--fg"),
      "editor.lineHighlightBackground": c("--surface-1"),
      "editor.lineHighlightBorder": c("--surface-1"),
      "editor.selectionBackground": c("--teal", "55"),
      "editor.inactiveSelectionBackground": c("--teal", "33"),
      "editor.selectionHighlightBackground": c("--teal", "26"),
      "editor.wordHighlightBackground": c("--teal", "26"),
      "editorCursor.foreground": c("--teal"),
      "editorBracketMatch.background": c("--teal-bg"),
      "editorBracketMatch.border": c("--teal"),
      "editorIndentGuide.background1": c("--line"),
      "editorIndentGuide.activeBackground1": c("--line-strong"),
      "editorWhitespace.foreground": c("--line"),
      "editorRuler.foreground": c("--line"),
      "editorError.foreground": c("--state-error"),
      "editorWarning.foreground": c("--state-warn"),
      "editorInfo.foreground": c("--state-info"),
      "editorWidget.background": c("--surface-2"),
      "editorWidget.border": c("--line-strong"),
      "editorSuggestWidget.background": c("--surface-2"),
      "editorSuggestWidget.border": c("--line-strong"),
      "editorSuggestWidget.selectedBackground": c("--teal-bg"),
      "editorHoverWidget.background": c("--surface-2"),
      "editorHoverWidget.border": c("--line-strong"),
      "input.background": c("--surface-0"),
      "input.border": c("--line-strong"),
      focusBorder: c("--focus"),
      "scrollbarSlider.background": c("--line-strong", "44"),
      "scrollbarSlider.hoverBackground": c("--line-strong", "77"),
      "scrollbarSlider.activeBackground": c("--line-strong", "99"),
      "diffEditor.insertedTextBackground": c("--state-ok", "33"),
      "diffEditor.insertedLineBackground": c("--state-ok-bg"),
      "diffEditor.removedTextBackground": c("--state-error", "33"),
      "diffEditor.removedLineBackground": c("--state-error-bg"),
      "diffEditorGutter.insertedLineBackground": c("--state-ok-bg"),
      "diffEditorGutter.removedLineBackground": c("--state-error-bg"),
    },
  };
}
