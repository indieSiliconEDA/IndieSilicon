// Keeps the app CSS on the new design tokens: no legacy token names, no raw colours outside theme.css.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const SRC = "src";
const LEGACY = ["bg-base", "bg-raised", "bg-sunken", "bg-hover", "bg-active", "border", "border-strong", "text", "text-dim", "text-faint", "accent", "accent-dim", "accent-fg", "danger", "warning", "ok", "info", "selection", "font-ui", "font-mono", "radius"];

/** Raw colours that are allowed, with the reason. Key: path under src/ using "/". Value: the exact literals allowed. */
const ALLOWED: Record<string, string[]> = {
  // Modal scrim: black at 55% darkens either theme; there is no token because it is not a surface.
  "ui/ui.css": ["rgb(0 0 0 / 55%)"],
  // Last-resort xterm colours when the CSS variables are missing (jsdom); the real values come from the tokens.
  "features/terminal/instances.ts": ["#0b0f12", "#e6edf1", "#5eead4", "#0f3330"],
  // KLayout renders the layout for a black background in both themes; a themed surface would wash out the layers.
  "features/layout/layout.css": ["#000"],
};

function files(dir: string): string[] {
  return readdirSync(dir).flatMap((n) => {
    const p = join(dir, n);
    return statSync(p).isDirectory() ? files(p) : [p];
  });
}
const rel = (p: string) => p.split(String.fromCharCode(92)).join("/").replace(/^src\//, "");
const sources = files(SRC).filter((p) => /\.(css|ts|tsx)$/.test(p) && !/\.test\.tsx?$/.test(p) && !rel(p).startsWith("features/gallery/") && rel(p) !== "styles/theme.css");

describe("app CSS uses the design tokens", () => {
  const names = LEGACY.join("|");
  const legacy = new RegExp("var[(]--(" + names + ")[,)]|[\"'`]--(" + names + ")[\"'`]");
  it("references no legacy token name", () => {
    expect(sources.length).toBeGreaterThan(50); // the scan really sees the app
    const bad = sources.filter((p) => legacy.test(readFileSync(p, "utf8"))).map(rel);
    expect(bad).toEqual([]);
  });

  it("has no raw colour literal outside theme.css (except the allow-list)", () => {
    const colour = /#[0-9a-fA-F]{3,8}\b|\brgba?\([^)]*\)|\bhsla?\([^)]*\)/g;
    const bad: string[] = [];
    for (const p of sources) {
      const text = readFileSync(p, "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
      for (const m of text.matchAll(colour)) if (!(ALLOWED[rel(p)] ?? []).includes(m[0])) bad.push(`${rel(p)}: ${m[0]}`);
    }
    expect(bad).toEqual([]);
  });

  it("theme.css defines no legacy token", () => {
    const css = readFileSync(join(SRC, "styles/theme.css"), "utf8");
    for (const n of LEGACY) expect(css).not.toMatch(new RegExp("--" + n + "[ ]*:"));
  });
});

describe("hit targets", () => {
  it("the flow node menu button and the Tests check box are at least 24 px", () => {
    const css = (p: string) => readFileSync(join(SRC, p), "utf8");
    expect(css("features/flow/flow.css")).toMatch(/\.flow-node__more\.ui-btn \{\s*width: 24px;[^}]*height: 24px;/);
    expect(css("features/tests/tests.css")).toMatch(/\.tests-options input\[type="checkbox"\] \{[^}]*width: 24px;[^}]*height: 24px;/);
  });
});
