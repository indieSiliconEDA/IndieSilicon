import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { contributions, runCommand } from "../../core/registry.ts";
import { tabsStore } from "../../core/tabs.ts";
import { MENUS } from "../../shell/menus.ts";
import { ManualTab, forTab } from "./ManualTab.tsx";
import "../index.ts";

vi.mock("@xterm/xterm", () => ({ Terminal: class {} }));
vi.mock("@xterm/addon-fit", () => ({ FitAddon: class {} }));

afterEach(cleanup);

describe("User Manual", () => {
  it("drops HTML comments and keeps the text of in-page links", () => {
    expect(forTab("a <!-- gen -->\n- [`indie sim`](#indie-sim)\n[site](https://x)")).toBe("a - `indie sim`\n[site](https://x)");
  });

  it("is in the File menu and opens a tab", async () => {
    expect(MENUS.find((m) => m.label === "File")?.entries.map((e) => e.command)).toContain("help.manual");
    await runCommand("help.manual");
    expect(tabsStore.get().activeId).toBe("manual");
  });

  it("explains the app, lists every app command, and documents every indie command", () => {
    render(<ManualTab />);
    expect(screen.getByText("The five stages")).toBeTruthy();

    fireEvent.click(screen.getByRole("tab", { name: "App commands" }));
    const rows = screen.getAllByRole("row").slice(1);
    expect(rows).toHaveLength(contributions.commands().length);
    expect(screen.getByRole("row", { name: /Keyboard shortcuts Help > Keyboard Shortcuts/ })).toBeTruthy();

    fireEvent.click(screen.getByRole("tab", { name: "Command line (indie)" }));
    for (const cmd of ["indie sim", "indie flow", "indie pdk install"]) {
      expect(screen.getAllByText(new RegExp(`^${cmd}\\b`)).length).toBeGreaterThan(0);
    }
  });
});
