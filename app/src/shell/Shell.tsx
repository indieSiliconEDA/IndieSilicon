import { useEffect } from "react";
import { Logo } from "../ui/index.ts";
import { LIMITS, layoutStore, setSize, useStage } from "../core/layout.ts";
import { inStage } from "../core/stages.ts";
import { useStore } from "../core/store.ts";
import { ActivityBar, SideBar } from "./ActivityBar.tsx";
import { BottomPanel } from "./BottomPanel.tsx";
import { EditorArea } from "./EditorArea.tsx";
import { Splitter } from "./Splitter.tsx";
import { StatusBar } from "./StatusBar.tsx";
import { useContributions } from "../core/registry.ts";
import { LearningStrip } from "./LearningStrip.tsx";
import { MenuBar } from "./MenuBar.tsx";
import { ShellDialogs } from "./ShellDialogs.tsx";
import { StageBar } from "./StageBar.tsx";
import { useShortcuts } from "./useShortcuts.ts";
import "./stage.css";

/**
 * The window layout. It renders registry slots only; it never imports a feature
 * (features/index.ts does that, once, in main.tsx).
 */
export function Shell() {
  const layout = useStore(layoutStore);
  const stage = useStage();
  useShortcuts();
  const activities = useContributions("activities");
  const inspectors = useContributions("inspectors").filter((i) => inStage(i, stage));
  const leftOpen = activities.some((a) => a.id === layout.leftActivity && (a.side ?? "left") === "left" && a.view && inStage(a, stage));
  // The left bar always has a view selected: a stage that has one, but none open (a layout saved collapsed, a stage switch), opens its first.
  const firstLeft = activities.find((a) => (a.side ?? "left") === "left" && a.view && inStage(a, stage))?.id;
  useEffect(() => {
    if (!leftOpen && firstLeft) layoutStore.set((s) => ({ ...s, leftActivity: firstLeft }));
  }, [leftOpen, firstLeft]);
  const rightOpen = activities.some((a) => a.id === layout.rightActivity && a.side === "right" && a.view);

  return (
    <div className="shell">
      <header className="topbar ui-scope">
        <div className="topbar__menu">
          <span className="topbar__title">
            <Logo size={20} />
            IndieSilicon Studio
          </span>
          <MenuBar />
        </div>
        <StageBar />
        <LearningStrip />
      </header>
      <div className="shell__body">
        <ActivityBar side="left" />
        {(leftOpen || inspectors.length > 0) && (
          <>
            {/* The left column: the side bar on top and the details of the selection (file, cell, check...) below it. */}
            <div className="shell__side shell__side--left" style={{ width: layout.leftWidth }}>
              {leftOpen && (
                <div className="shell__side-top">
                  <SideBar side="left" />
                </div>
              )}
              {inspectors.length > 0 && (
                <>
                  {leftOpen && (
                    <Splitter orientation="horizontal" size={layout.inspectorHeight} direction={-1} onResize={(v) => setSize("inspectorHeight", v)} label="Resize details" {...LIMITS.inspector} />
                  )}
                  <aside className="shell__inspector" aria-label="Inspector" style={leftOpen ? { height: layout.inspectorHeight } : undefined}>
                    {inspectors.map((i) => (
                      <section key={i.id} aria-label={i.label}>
                        <i.component />
                      </section>
                    ))}
                  </aside>
                </>
              )}
            </div>
            <Splitter orientation="vertical" size={layout.leftWidth} direction={1} onResize={(v) => setSize("leftWidth", v)} label="Resize side bar" {...LIMITS.side} />
          </>
        )}
        <main className="shell__main">
          <div className="shell__editor">
            <EditorArea />
          </div>
          {layout.bottomOpen && (
            <Splitter orientation="horizontal" size={layout.bottomHeight} direction={-1} onResize={(v) => setSize("bottomHeight", v)} label="Resize panel" {...LIMITS.bottom} />
          )}
          <div className="shell__bottom" style={layout.bottomOpen ? { height: layout.bottomHeight } : undefined}>
            <BottomPanel />
          </div>
        </main>
        {rightOpen && (
          <>
            <Splitter orientation="vertical" size={layout.rightWidth} direction={-1} onResize={(v) => setSize("rightWidth", v)} label="Resize secondary side bar" {...LIMITS.side} />
            <div className="shell__side" style={{ width: layout.rightWidth }}>
              <SideBar side="right" />
            </div>
          </>
        )}
        <ActivityBar side="right" />
      </div>
      <StatusBar />
      <ShellDialogs />
    </div>
  );
}
