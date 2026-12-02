/// <reference types="node" />
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// Reads src/index.css from disk and checks the WCAG ratios of the palette in both themes (same approach as app/src/ui/tokens.test.ts).
const css = readFileSync("src/index.css", "utf8");

function tokens(mode: "dark" | "light"): Record<string, string> {
  const sel = mode === "dark" ? ':root,\n:root[data-theme="dark"] {' : ':root[data-theme="light"] {';
  const start = css.indexOf(sel);
  if (start < 0) throw new Error(`no ${mode} token block`);
  const body = css.slice(start + sel.length, css.indexOf("}", start));
  const out: Record<string, string> = {};
  for (const m of body.matchAll(/(--[\w-]+):\s*(#[0-9a-fA-F]{6})\s*;/g)) out[m[1]] = m[2];
  return out;
}
const lum = (hex: string) => {
  const c = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255).map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
};
export const contrast = (a: string, b: string) => {
  const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
};

const surfaces = ["--surface-0", "--surface-1", "--surface-2", "--surface-3"];
const text = ["--fg", "--fg-muted", "--fg-subtle", "--teal", "--teal-strong"];

describe("contrast()", () => {
  it("matches the WCAG reference values", () => {
    expect(contrast("#000000", "#ffffff")).toBeCloseTo(21, 5);
    expect(contrast("#777777", "#ffffff")).toBeCloseTo(4.48, 2);
  });
});

describe.each(["dark", "light"] as const)("%s palette", (mode) => {
  const t = tokens(mode);
  const get = (n: string) => {
    if (!t[n]) throw new Error(`${n} missing from the ${mode} block`);
    return t[n];
  };
  it.each(text.flatMap((fg) => surfaces.map((bg) => [fg, bg] as const)))("%s on %s is at least 4.5:1", (fg, bg) => {
    expect(contrast(get(fg), get(bg))).toBeGreaterThanOrEqual(4.5);
  });
  it("on-teal text is readable on the teal button, in its hover colour too", () => {
    expect(contrast(get("--teal-fg"), get("--teal"))).toBeGreaterThanOrEqual(4.5);
    expect(contrast(get("--teal-fg"), get("--teal-strong"))).toBeGreaterThanOrEqual(4.5);
  });
  it("text on the teal tint (banner) is at least 4.5:1", () => {
    expect(contrast(get("--fg"), get("--teal-bg"))).toBeGreaterThanOrEqual(4.5);
    expect(contrast(get("--teal-strong"), get("--teal-bg"))).toBeGreaterThanOrEqual(4.5);
  });
  it("control borders and the focus ring are at least 3:1 on every surface", () => {
    for (const bg of surfaces) {
      expect(contrast(get("--line-strong"), get(bg))).toBeGreaterThanOrEqual(3);
      expect(contrast(get("--focus"), get(bg))).toBeGreaterThanOrEqual(3);
    }
  });
  it("state colours used for status text are at least 4.5:1 on the page background", () => {
    for (const n of ["--state-ok", "--state-warn", "--state-error"]) expect(contrast(get(n), get("--surface-0"))).toBeGreaterThanOrEqual(4.5);
  });
  it("defines the same tokens as the other theme", () => {
    expect(Object.keys(t).sort()).toEqual(Object.keys(tokens(mode === "dark" ? "light" : "dark")).sort());
  });
});
