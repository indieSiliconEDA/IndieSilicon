import { useEffect, useId, useRef, useState } from "react";
import type { KeyboardEvent, ReactNode } from "react";

import { Button } from "./Button.tsx";
import type { ButtonVariant } from "./Button.tsx";

export interface MenuItem {
  id: string;
  label: string;
  onSelect: () => void;
  disabled?: boolean;
}

/** A button that opens a menu. Arrows, Home, End move; Enter or Space picks; Escape or Tab closes. */
export function Menu({ label, items, variant = "secondary", children }: { label: string; items: MenuItem[]; variant?: Exclude<ButtonVariant, "icon">; children?: ReactNode }) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLSpanElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const menuId = useId();
  const enabled = () => items.map((it, i) => (it.disabled ? -1 : i)).filter((i) => i >= 0);
  const focusAt = (i: number | undefined) => i !== undefined && refs.current[i]?.focus();

  // Focus the first entry when the menu opens.
  useEffect(() => {
    if (open) focusAt(enabled()[0]);
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => !root.current?.contains(e.target as Node) && setOpen(false);
    document.addEventListener("mousedown", away);
    return () => document.removeEventListener("mousedown", away);
  }, [open]);

  const close = (refocus: boolean) => {
    setOpen(false);
    if (refocus) trigger.current?.focus();
  };
  const onTriggerKey = (e: KeyboardEvent) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      setOpen(true);
    }
  };
  const onItemKey = (e: KeyboardEvent, i: number) => {
    const list = enabled();
    const at = list.indexOf(i);
    const target = { ArrowDown: list[(at + 1) % list.length], ArrowUp: list[(at - 1 + list.length) % list.length], Home: list[0], End: list[list.length - 1] }[e.key];
    if (target !== undefined) {
      e.preventDefault();
      focusAt(target);
    } else if (e.key === "Escape") {
      e.preventDefault();
      close(true);
    } else if (e.key === "Tab") close(false);
  };

  return (
    <span className="ui-menu" ref={root}>
      <Button ref={trigger} variant={variant} aria-haspopup="menu" aria-expanded={open} aria-controls={open ? menuId : undefined} onClick={() => setOpen(!open)} onKeyDown={onTriggerKey}>
        {children ?? label}
      </Button>
      {open && (
        <div role="menu" id={menuId} aria-label={label} className="ui-menu__list">
          {items.map((it, i) => (
            <button
              key={it.id}
              ref={(el) => void (refs.current[i] = el)}
              type="button"
              role="menuitem"
              tabIndex={-1}
              disabled={it.disabled}
              className="ui-menu__item"
              onKeyDown={(e) => onItemKey(e, i)}
              onClick={() => {
                close(true);
                it.onSelect();
              }}
            >
              {it.label}
            </button>
          ))}
        </div>
      )}
    </span>
  );
}
