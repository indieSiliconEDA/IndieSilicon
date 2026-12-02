import { useId, useState } from "react";
import type { KeyboardEvent } from "react";

import { closeDialog } from "../core/dialogs.ts";
import { useContributions } from "../core/registry.ts";
import { Dialog } from "../ui/index.ts";
import { fuzzyFilter } from "./fuzzy.ts";
import { runSafely } from "./runSafely.ts";

/** Ctrl+K: every registered command, fuzzy filtered. Arrows move, Enter runs, Escape closes. */
export function CommandPalette({ open }: { open: boolean }) {
  const all = useContributions("commands");
  return (
    <Dialog open={open} title="Command palette" onClose={closeDialog}>
      <PaletteBody commands={all.filter((c) => c.id !== "palette.open")} />
    </Dialog>
  );
}

function PaletteBody({ commands }: { commands: { id: string; title: string }[] }) {
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const listId = useId();
  const shown = fuzzyFilter(commands, query, (c) => `${c.title} ${c.id}`);
  const active = Math.min(index, shown.length - 1);

  const pick = (id: string) => {
    closeDialog();
    runSafely(id);
  };
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const step = e.key === "ArrowDown" ? 1 : -1;
      setIndex(shown.length ? (active + step + shown.length) % shown.length : 0);
    } else if (e.key === "Enter" && shown[active]) {
      e.preventDefault();
      pick(shown[active].id);
    }
  };

  return (
    <div className="palette">
      <input
        type="text"
        className="palette__input"
        placeholder="Type a command"
        aria-label="Search commands"
        role="combobox"
        aria-expanded="true"
        aria-controls={listId}
        aria-activedescendant={shown[active] ? `${listId}-${active}` : undefined}
        value={query}
        onChange={(e) => {
          setQuery(e.target.value);
          setIndex(0);
        }}
        onKeyDown={onKeyDown}
      />
      <ul id={listId} role="listbox" aria-label="Commands" className="palette__list">
        {shown.map((c, i) => (
          <li
            key={c.id}
            id={`${listId}-${i}`}
            role="option"
            aria-selected={i === active}
            className="palette__item"
            onMouseMove={() => setIndex(i)}
            onClick={() => pick(c.id)}
          >
            <span>{c.title}</span>
            <code className="palette__id">{c.id}</code>
          </li>
        ))}
      </ul>
      {shown.length === 0 && (
        <div className="palette__empty" role="status">
          No command matches.
        </div>
      )}
    </div>
  );
}
