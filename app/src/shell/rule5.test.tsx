// Rule 5 (CLAUDE.md): Learning PDKs (asap7, nangate45, gt2n, osu025) never show tapeout or "manufacturing-ready" UI.
// 1. A sweep of the source: every string that could say it is listed below with the reason it is allowed.
// 2. A render sweep: every surface the fixtures can reach with a Learning PDK (stage bar and strip on all stages, palette,
//    menus, dialogs, Home, the signoff page and its browser) is scanned for text and for title, aria-label and placeholder.
// "Not manufacturable" is the correct Learning banner, so the words are matched in their ready/tapeout senses only.

import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { closeDialog, openDialog } from "../core/dialogs.ts";
import { layoutStore, setStage } from "../core/layout.ts";
import { registerFeature, resetRegistry } from "../core/registry.ts";
import { STAGES } from "../core/stages.ts";
import { tabsStore } from "../core/tabs.ts";
import { HomeTab } from "../features/home/HomeTab.tsx";
import { recentStore, summaryStore } from "../features/home/api.ts";
import { projectStore } from "../features/project/api.ts";
import { signoffStore } from "../features/signoff/api.ts";
import { parseReport } from "../features/signoff/parse.ts";
import { SignoffReportView } from "../features/signoff/SignoffView.tsx";
import { statusStore } from "../features/stages/api.ts";
import { LEARNING_PROJECT } from "../features/stages/fixtures.ts";
import { SignoffBrowser } from "../features/workspaces/synth-impl-analyze/SignoffBrowser.tsx";
import { parseProjectSummary, parseRecentProjects } from "../ipc/index.ts";
import { MENUS } from "./menus.ts";
import { Shell } from "./Shell.tsx";

const LEARNING_PDKS = ["asap7", "nangate45", "gt2n", "osu025"];
const FORBIDDEN = /tape-?out|manufacturing[- ]ready|ready (for|to) (fab|production|manufactur|tape)|fab[- ]ready|production[- ]ready|\bshuttle\b/i;

const sources = import.meta.glob(["../**/*.ts", "../**/*.tsx", "!../**/*.test.*", "!../ipc/fixtures/**"], { eager: true, query: "?raw", import: "default" }) as Record<string, string>;
const json = import.meta.glob(["../ipc/fixtures/*.json", "../features/signoff/fixtures/*.json"], { eager: true, import: "default" });
const fx = (path: string): unknown => json[path];

describe("source sweep", () => {
  // file -> why a hit there is fine. Each must still be gated, see the reason.
  const ALLOWED: Record<string, { hits: number; why: string }> = {
    "../features/gallery/Gallery.tsx": { hits: 1, why: "dev-only gallery (import.meta.env.DEV, not in the build); the text says 'not for tapeout'" },
    "../features/signoff/SignoffView.tsx": { hits: 1, why: "the 'Manufacturing-ready' banner, shown only when verdictOf() says ready, which needs report.manufacturable (model.ts)" },
    "../features/signoff/types.ts": { hits: 1, why: "'Shuttle precheck' label; selection.ts drops that group when the PDK is not manufacturable" },
    // Tiny Tapeout export (ADR-021): its toolbar button is hidden unless the PDK is Fab and one TT
    // builds on (index.tsx, tested), and the tab renders no shuttle wording otherwise (tinytapeout.test.tsx).
    "../features/index.ts": { hits: 1, why: "the `import \"./tinytapeout\"` line" },
    "../features/tinytapeout/TinyTapeoutTab.tsx": { hits: 10, why: "the tab, after its `supported` check" },
    "../features/tinytapeout/api.ts": { hits: 10, why: "the tab's store" },
    "../features/tinytapeout/bridge.ts": { hits: 6, why: "the tab's Tauri commands" },
    "../features/tinytapeout/index.tsx": { hits: 8, why: "the toolbar button, hidden unless the PDK is Fab and TT-supported" },
  };

  it("finds the forbidden wording only where it is gated", () => {
    const hits: Record<string, number> = {};
    for (const [file, text] of Object.entries(sources)) {
      const lines = text.split(/\r?\n/).filter((l) => !/^\s*(\/\/|\*|\/\*)/.test(l));
      const n = lines.filter((l) => FORBIDDEN.test(l)).length;
      if (n) hits[file] = n;
    }
    expect(hits).toEqual(Object.fromEntries(Object.entries(ALLOWED).map(([f, a]) => [f, a.hits])));
  });
});

/** All the text a user can read or hear: text nodes plus title, aria-label, placeholder and alt. */
function surface(): string {
  const attrs = [...document.body.querySelectorAll("[title], [aria-label], [placeholder], [alt]")].flatMap((e) => ["title", "aria-label", "placeholder", "alt"].map((a) => e.getAttribute(a) ?? ""));
  return [document.body.textContent ?? "", ...attrs].join("\n");
}
const clean = (where: string) => expect(surface().match(FORBIDDEN), where).toBeNull();

beforeEach(() => {
  act(() => {
    setStage("design");
    layoutStore.set((s) => ({ ...s, leftActivity: null, rightActivity: null, bottomOpen: false }));
    statusStore.set(LEARNING_PROJECT);
    projectStore.set({ info: { name: "counter", root: "C:/work/counter", top: "counter", backends: [] }, tree: [], loading: false, error: null });
  });
  // Every menu entry exists as a command, so every menu label is rendered.
  registerFeature({ id: "all-menu-commands", commands: [...new Set(MENUS.flatMap((m) => m.entries.map((e) => e.command)))].map((id) => ({ id, title: `Command ${id}`, run: () => undefined })) });
});
afterEach(() => {
  cleanup();
  act(() => closeDialog());
  resetRegistry();
  tabsStore.set({ tabs: [], activeId: null, dirty: {} });
  projectStore.set({ info: null, tree: [], loading: false, error: null });
  signoffStore.set((s) => ({ ...s, report: null }));
  summaryStore.set(null);
});

describe.each(LEARNING_PDKS)("render sweep, Learning PDK %s", (pdk) => {
  it("the stage bar and the strip on every stage, the palette and the dialogs", () => {
    render(<Shell />);
    for (const s of STAGES) {
      act(() => setStage(s.id));
      clean(`stage ${s.id}`);
    }
    for (const menu of within(screen.getByRole("navigation", { name: "Application menu" })).getAllByRole("button")) {
      fireEvent.click(menu);
      clean(`menu ${menu.textContent}`);
      fireEvent.keyDown(screen.getByRole("menu").querySelector("[role=menuitem]")!, { key: "Escape" });
    }
    for (const d of ["palette", "shortcuts", "about"] as const) {
      act(() => openDialog(d));
      clean(`dialog ${d}`);
      act(() => closeDialog());
    }
  });

  it("Home", () => {
    act(() => {
      summaryStore.set(parseProjectSummary({ ...(fx("../ipc/fixtures/project_summary_learning.json") as object), pdk }));
      recentStore.set(parseRecentProjects(fx("../ipc/fixtures/recent_projects.json")));
    });
    render(<HomeTab />);
    clean("home");
  });

  it("the signoff page and its browser, with every check green and with the core saying ready", () => {
    const learning = parseReport({ ...(fx("../features/signoff/fixtures/report_learning.json") as object), pdk });
    for (const report of [learning, { ...learning, ready: true, blockers: [] }]) {
      act(() => signoffStore.set((s) => ({ ...s, report, loading: false })));
      const { unmount } = render(
        <>
          <SignoffReportView report={report} />
          <SignoffBrowser />
        </>,
      );
      clean(`signoff, ready=${report.ready}`);
      unmount();
    }
  });
});
