import { useRef } from "react";
import type { KeyboardEvent } from "react";

import { layoutStore, panelId, showBottomPanel, toggleBottom, useStage } from "../core/layout.ts";
import { useContributions } from "../core/registry.ts";
import { inStage } from "../core/stages.ts";
import { useStore } from "../core/store.ts";
import { ChevronDown, ChevronRight } from "../ui/icons.ts";

/** The dock: Runs | Logs | Messages | ... as a tab list (arrows, Home and End move between the tabs). */
export function BottomPanel() {
  const stage = useStage();
  const panels = useContributions("bottomPanels").filter((p) => inStage(p, stage));
  const { bottomOpen, bottomPanel } = useStore(layoutStore, (s) => ({ bottomOpen: s.bottomOpen, bottomPanel: s.bottomPanel }));
  const active = panels.find((p) => p.id === panelId(bottomPanel)) ?? panels[0];
  const tabs = useRef<(HTMLButtonElement | null)[]>([]);

  const onKeyDown = (e: KeyboardEvent, i: number) => {
    const last = panels.length - 1;
    const next = { ArrowRight: i === last ? 0 : i + 1, ArrowLeft: i === 0 ? last : i - 1, Home: 0, End: last }[e.key];
    if (next === undefined) return;
    e.preventDefault();
    showBottomPanel(panels[next]!.id);
    tabs.current[next]?.focus();
  };

  return (
    <section className="bottom" aria-label="Panel">
      <div className="bottom__tabs">
        <div className="bottom__tablist" role="tablist" aria-label="Dock">
        {panels.map((p, i) => {
          const selected = bottomOpen && active?.id === p.id;
          return (
            <button
              key={p.id}
              ref={(el) => void (tabs.current[i] = el)}
              type="button"
              role="tab"
              id={`dock-tab-${p.id}`}
              aria-selected={selected}
              aria-controls={selected ? `dock-panel-${p.id}` : undefined}
              tabIndex={active?.id === p.id ? 0 : -1}
              className={`bottom__tab${selected ? " active" : ""}`}
              onClick={() => showBottomPanel(p.id)}
              onKeyDown={(e) => onKeyDown(e, i)}
            >
              {p.label}
              {p.Badge && <p.Badge />}
            </button>
          );
        })}
        </div>
        <div className="bottom__spacer" />
        <button type="button" className="icon-btn" title={bottomOpen ? "Hide panel" : "Show panel"} aria-label={bottomOpen ? "Hide panel" : "Show panel"} onClick={toggleBottom}>
          {bottomOpen ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronRight size={14} aria-hidden="true" />}
        </button>
      </div>
      {bottomOpen && active && (
        <div className="bottom__body" role="tabpanel" id={`dock-panel-${active.id}`} aria-labelledby={`dock-tab-${active.id}`}>
          <active.component />
        </div>
      )}
    </section>
  );
}
