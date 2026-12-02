import { Children, cloneElement, useEffect, useId, useRef, useState } from "react";
import type { ReactElement } from "react";

/**
 * Describes its single child (aria-describedby). Shows on keyboard focus at once and on hover after
 * `delay` ms; Escape hides it. Keep the text supplementary: touch users never see it.
 * shortcut: always renders below the child, no collision handling; upgrade when a tooltip clips at an edge.
 */
export function Tooltip({ text, delay = 400, children }: { text: string; delay?: number; children: ReactElement<{ "aria-describedby"?: string }> }) {
  const id = useId();
  const [open, setOpen] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const show = (wait: number) => {
    clearTimeout(timer.current);
    timer.current = setTimeout(() => setOpen(true), wait);
  };
  const hide = () => {
    clearTimeout(timer.current);
    setOpen(false);
  };
  useEffect(() => () => clearTimeout(timer.current), []);

  return (
    <span className="ui-tip" onMouseEnter={() => show(delay)} onMouseLeave={hide} onFocus={() => show(0)} onBlur={hide} onKeyDown={(e) => e.key === "Escape" && hide()}>
      {cloneElement(Children.only(children), { "aria-describedby": id })}
      <span role="tooltip" id={id} className="ui-tip__bubble" hidden={!open}>
        {text}
      </span>
    </span>
  );
}
