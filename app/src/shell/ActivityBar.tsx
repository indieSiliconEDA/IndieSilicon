import { useStore } from "../core/store.ts";
import { layoutStore, toggleActivity, useStage } from "../core/layout.ts";
import { useContributions } from "../core/registry.ts";
import { tabsStore } from "../core/tabs.ts";
import type { ActivityContribution } from "../core/registry.ts";
import { inStage } from "../core/stages.ts";

/** The left rail shows the activities of the current stage; the right slot (AI assistant) shows in every stage. */
export function ActivityBar({ side }: { side: "left" | "right" }) {
  const stage = useStage();
  const all = useContributions("activities");
  const open = useStore(layoutStore, (s) => (side === "left" ? s.leftActivity : s.rightActivity));
  const frontTab = useStore(tabsStore, (s) => s.activeId);
  const items = all.filter((a) => (a.side ?? "left") === side && (side === "right" || a.position === "bottom" || inStage(a, stage)));
  if (items.length === 0 && side === "right") return null;

  const button = (a: ActivityContribution) => (
    <button
      key={a.id}
      type="button"
      className={`activity-btn${(open === a.id && a.view) || (a.tab !== undefined && a.tab === frontTab) ? " active" : ""}`}
      title={a.label}
      aria-label={a.label}
      aria-pressed={a.view ? open === a.id : a.tab !== undefined ? a.tab === frontTab : undefined}
      onClick={() => (a.view ? toggleActivity(side, a.id) : a.run?.())}
    >
      {a.icon}
    </button>
  );

  return (
    <nav className={`activity-bar activity-bar--${side}`} aria-label={`${side} activity bar`}>
      {items.filter((a) => a.position !== "bottom").map(button)}
      <div className="activity-bar__spacer" />
      {items.filter((a) => a.position === "bottom").map(button)}
    </nav>
  );
}

/** The view of the open activity of one side, or null when the side bar is collapsed. */
export function SideBar({ side }: { side: "left" | "right" }) {
  const stage = useStage();
  const all = useContributions("activities");
  const open = useStore(layoutStore, (s) => (side === "left" ? s.leftActivity : s.rightActivity));
  const active = all.find((a) => a.id === open && (a.side ?? "left") === side && a.view && (side === "right" || inStage(a, stage)));
  if (!active?.view) return null;
  const View = active.view;
  return (
    <aside className="sidebar" aria-label={active.label}>
      <View />
    </aside>
  );
}
