// Design-token helpers: WCAG 2.x contrast and the list of colour pairs the palette must pass.
// The test reads styles/theme.css, so the proof is about the shipped values, not a copy.

export type TokenSet = Record<string, string>;
export type Mode = "dark" | "light";

function channel(v: number): number {
  const c = v / 255;
  return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

function luminance(hex: string): number {
  const m = /^#([0-9a-f]{6})$/i.exec(hex.trim());
  if (!m) throw new Error(`not a #rrggbb colour: '${hex}'`);
  const n = parseInt(m[1]!, 16);
  return 0.2126 * channel((n >> 16) & 255) + 0.7152 * channel((n >> 8) & 255) + 0.0722 * channel(n & 255);
}

/** WCAG contrast ratio, 1 to 21. */
export function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
  return (hi + 0.05) / (lo + 0.05);
}

/** Custom properties of every `:root` block that targets `mode` (a bare `:root` counts as dark). */
export function tokenSet(css: string, mode: Mode): TokenSet {
  const out: TokenSet = {};
  for (const block of css.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const selector = block[1]!.replace(/@import[^;]*;/g, "");
    if (!/:root/.test(selector)) continue;
    const themed = selector.match(/data-theme="(\w+)"/);
    const bare = selector.split(",").some((s) => s.trim() === ":root");
    if (!(themed ? themed[1] === mode : bare && mode === "dark")) continue;
    for (const d of block[2]!.matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) out[d[1]!] = d[2]!.trim();
  }
  return out;
}

export interface Pair {
  fg: string;
  bg: string;
  /** Minimum ratio: 4.5 for text, 3 for UI components. */
  min: 4.5 | 3;
  use: "text" | "ui";
}

const SURFACES = ["--surface-0", "--surface-1", "--surface-2", "--surface-3"];
const STATES = ["ok", "warn", "error", "info", "learning"].map((s) => `--state-${s}`);

const text = (fg: string, bg: string): Pair => ({ fg, bg, min: 4.5, use: "text" });
const ui = (fg: string, bg: string): Pair => ({ fg, bg, min: 3, use: "ui" });

/** Every pair the components use. Keep in step with ui/ui.css. */
export const PAIRS: Pair[] = [
  ...SURFACES.flatMap((s) => [
    ...["--fg", "--fg-muted", "--fg-subtle", "--teal", "--teal-strong", ...STATES].map((f) => text(f, s)),
    ...["--line-strong", "--focus", "--teal"].map((f) => ui(f, s)),
  ]),
  text("--teal-fg", "--teal"),
  text("--teal-fg", "--teal-strong"),
  text("--fg", "--teal-bg"),
  text("--teal-strong", "--teal-bg"),
  ...STATES.map((s) => text(s, `${s}-bg`)),
  ...STATES.map((s) => ui(s, `${s}-bg`)),
];
