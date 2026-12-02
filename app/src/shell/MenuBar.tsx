import { useContributions } from "../core/registry.ts";
import { Menu } from "../ui/index.ts";
import { MENUS } from "./menus.ts";
import { runSafely } from "./runSafely.ts";
import type { MenuItem } from "../ui/index.ts";

export function MenuBar() {
  const registered = new Set(useContributions("commands").map((c) => c.id));
  return (
    <nav className="menubar" aria-label="Application menu">
      {MENUS.map((m) => {
        const items: MenuItem[] = m.entries
          .filter((e) => registered.has(e.command))
          .map((e) => ({ id: e.command, label: e.hint ? `${e.label} (${e.hint})` : e.label, onSelect: () => runSafely(e.command) }));
        return items.length > 0 ? <Menu key={m.label} label={m.label} variant="ghost" items={items} /> : null;
      })}
    </nav>
  );
}
