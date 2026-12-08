import { runCommand, useContributions } from "../core/registry.ts";
import { useStore } from "../core/store.ts";
import { useRef, useState } from "react";

import { activateTab, moveTab, tabsStore } from "../core/tabs.ts";
import { Button, EmptyState, icons } from "../ui/index.ts";
import { requestCloseTab } from "./closeTab.ts";

export function EditorArea() {
  const { tabs, activeId, dirty } = useStore(tabsStore);
  const views = useContributions("tabViews");
  const hasHome = useContributions("commands").some((c) => c.id === "home.open");
  const dragged = useRef<string | null>(null);
  const [dropAt, setDropAt] = useState<string | null>(null);

  return (
    <div className="editor-area ui-scope">
      <div className="et-tabs" role="tablist">
        {tabs.map((t, i) => (
          <div
            key={t.id}
            className={`et-tab${t.id === activeId ? " et-tab--active" : ""}${t.id === dropAt ? " et-tab--drop" : ""}`}
            role="presentation"
            draggable
            onDragStart={(e) => {
              dragged.current = t.id;
              e.dataTransfer.effectAllowed = "move";
            }}
            onDragOver={(e) => {
              if (!dragged.current) return;
              e.preventDefault();
              setDropAt(t.id);
            }}
            onDragLeave={() => setDropAt((d) => (d === t.id ? null : d))}
            onDrop={(e) => {
              e.preventDefault();
              if (dragged.current) moveTab(dragged.current, i);
              dragged.current = null;
              setDropAt(null);
            }}
            onDragEnd={() => {
              dragged.current = null;
              setDropAt(null);
            }}
          >
            <button
              type="button"
              role="tab"
              aria-selected={t.id === activeId}
              aria-keyshortcuts="Control+Shift+PageUp Control+Shift+PageDown"
              className="et-tab__label"
              title={String(t.params?.["path"] ?? t.title)}
              onClick={() => activateTab(t.id)}
              onKeyDown={(e) => {
                if (!e.ctrlKey || !e.shiftKey || (e.key !== "PageUp" && e.key !== "PageDown")) return;
                e.preventDefault();
                moveTab(t.id, i + (e.key === "PageUp" ? -1 : 1));
              }}
            >
              {t.title}
              {dirty[t.id] && (
                <span className="et-tab__dirty" role="img" aria-label="unsaved changes">
                  <icons.Circle size={8} fill="currentColor" aria-hidden="true" />
                </span>
              )}
            </button>
            <button type="button" className="et-tab__close" aria-label={`Close ${t.title}`} title={`Close ${t.title}`} onClick={() => requestCloseTab(t.id)}>
              <icons.X size={12} aria-hidden="true" />
            </button>
          </div>
        ))}
      </div>
      <div className="editor-area__body">
        {tabs.length === 0 && (
          <div className="editor-area__empty">
            <EmptyState
              icon={<icons.FileText size={28} aria-hidden="true" />}
              title="Nothing is open"
              hint="Open a file from the Explorer, or click a problem."
              action={
                hasHome ? (
                  <Button onClick={() => void runCommand("home.open")}>
                    <icons.LayoutDashboard size={14} aria-hidden="true" />
                    Open the project dashboard
                  </Button>
                ) : undefined
              }
            />
          </div>
        )}
        {tabs.map((t) => {
          const view = views.find((v) => v.kind === t.kind);
          const active = t.id === activeId;
          if (!view) {
            return active ? (
              <div key={t.id} className="editor-area__empty">
                <EmptyState icon={<icons.CircleAlert size={28} aria-hidden="true" />} title={`No view is registered for tabs of kind "${t.kind}".`} hint="Close this tab and open the item again." />
              </div>
            ) : null;
          }
          if (!active && !view.keepAlive) return null;
          const View = view.component;
          return (
            <div key={t.id} className="editor-area__view" hidden={!active}>
              <View tab={t} />
            </div>
          );
        })}
      </div>
    </div>
  );
}
