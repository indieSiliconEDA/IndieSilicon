import { useEffect, useRef } from "react";

import { useTheme } from "../../core/theme.ts";
import { useSettings } from "../settings/api.ts";
import { useProjectRoot } from "../project/api.ts";
import {
  adoptProject,
  chooseProfile,
  closeTerminal,
  ensureTerminal,
  loadProfiles,
  newTerminal,
  refreshTerminalOptions,
  restartTerminal,
  selectTerminal,
  useTerminals,
} from "./api.ts";
import type { TerminalEntry } from "./api.ts";
import { attachTerm, fitTerm, focusTerm } from "./instances.ts";

/** One terminal. The xterm instance outlives this component; it only borrows the container. */
function TerminalView({ entry, active }: { entry: TerminalEntry; active: boolean }) {
  const ref = useRef<HTMLDivElement>(null);
  const key = entry.key;

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    attachTerm(key, el);
    const observer = new ResizeObserver(() => fitTerm(key));
    observer.observe(el);
    return () => observer.disconnect();
  }, [key]);

  useEffect(() => {
    if (!active) return;
    fitTerm(key);
    focusTerm(key);
  }, [active, key]);

  return <div ref={ref} className="terminal__view" data-testid={`terminal-view-${key}`} hidden={!active} />;
}

export function TerminalPanel() {
  const { tabs, activeKey, profiles, profile } = useTerminals();
  const theme = useTheme();
  const settings = useSettings();

  useEffect(() => {
    void loadProfiles();
    void ensureTerminal();
  }, []);
  const root = useProjectRoot();
  useEffect(() => {
    if (root) void adoptProject();
  }, [root]);

  // Fonts from settings and colours from the theme apply to open terminals too.
  useEffect(() => {
    refreshTerminalOptions();
  }, [theme, settings.editor_font_family, settings.editor_font_size]);

  const active = tabs.find((t) => t.key === activeKey) ?? null;

  return (
    <div className="terminal">
      <div className="terminal__bar">
        <div className="terminal__tabs" role="tablist" aria-label="Terminals">
          {tabs.map((t) => (
            <div key={t.key} className={`terminal__tab${t.key === activeKey ? " active" : ""}`}>
              <button type="button" role="tab" aria-selected={t.key === activeKey} className="terminal__tab-label" onClick={() => selectTerminal(t.key)}>
                {t.title}
                {t.status === "exited" && <span className="dim"> (ended)</span>}
              </button>
              <button type="button" className="icon-btn" aria-label={`Close ${t.title}`} title="Close terminal" onClick={() => closeTerminal(t.key)}>
                ×
              </button>
            </div>
          ))}
        </div>
        <button type="button" className="icon-btn terminal__new" aria-label="New terminal" title="New terminal (same shell)" onClick={() => void newTerminal()}>
          +
        </button>
        {/* Picking a shell opens a terminal with it; + opens another of the same shell. */}
        <select
          aria-label="Terminal profile"
          title="Open a terminal with this shell"
          value={profile}
          onChange={(e) => {
            chooseProfile(e.target.value);
            void newTerminal(e.target.value);
          }}
        >
          {profiles.map((p) => (
            <option key={p.id} value={p.id}>
              {p.label}
            </option>
          ))}
        </select>
      </div>
      <div className="terminal__body">
        {tabs.map((t) => (
          <TerminalView key={t.key} entry={t} active={t.key === activeKey} />
        ))}
        {tabs.length === 0 && <div className="empty-hint">No terminal is open.</div>}
      </div>
      {active && (active.status === "exited" || active.status === "failed") && (
        <div className="terminal__ended" role="status">
          <span>{active.status === "failed" ? `Could not start: ${active.error ?? "unknown error"}` : `The process ended${active.exitCode === null ? "" : ` (code ${active.exitCode})`}.`}</span>
          <button type="button" onClick={() => void restartTerminal(active.key)}>
            Restart
          </button>
          <button type="button" onClick={() => closeTerminal(active.key)}>
            Close
          </button>
        </div>
      )}
    </div>
  );
}
