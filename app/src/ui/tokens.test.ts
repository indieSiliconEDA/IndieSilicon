/// <reference types="node" />
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { PAIRS, contrast, tokenSet } from "./tokens.ts";
import type { Mode } from "./tokens.ts";

// Read from disk: Vitest blanks CSS imports, even with ?raw.
const css = readFileSync("src/styles/theme.css", "utf8");

describe("contrast()", () => {
  it("matches the WCAG reference values", () => {
    expect(contrast("#000000", "#ffffff")).toBeCloseTo(21, 5);
    expect(contrast("#777777", "#ffffff")).toBeCloseTo(4.48, 2);
    expect(contrast("#ffffff", "#ffffff")).toBe(1);
  });
});

describe.each<Mode>(["dark", "light"])("%s palette", (mode) => {
  const set = tokenSet(css, mode);
  const value = (name: string) => {
    const v = set[name];
    if (!v) throw new Error(`token ${name} is missing from the ${mode} set`);
    return v;
  };

  it.each(PAIRS.map((p) => [p.fg, p.bg, p.min, p.use] as const))("%s on %s is at least %s:1 (%s)", (fg, bg, min) => {
    expect(contrast(value(fg), value(bg))).toBeGreaterThanOrEqual(min);
  });

  it("defines the same token names as the other theme", () => {
    const other = tokenSet(css, mode === "dark" ? "light" : "dark");
    const names = (s: Record<string, string>) => Object.keys(s).filter((k) => /^--(surface|fg|teal|state|line|focus)/.test(k)).sort();
    expect(names(set)).toEqual(names(other));
  });
});
