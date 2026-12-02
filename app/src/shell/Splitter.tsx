import { useRef } from "react";

interface SplitterProps {
  /** `vertical` is a thin vertical bar that resizes a width; `horizontal` resizes a height. */
  orientation: "vertical" | "horizontal";
  /** Current size in px of the element being resized. */
  size: number;
  /** +1 when dragging towards the positive axis grows the element, -1 when it shrinks it. */
  direction: 1 | -1;
  onResize: (size: number) => void;
  label: string;
  /** The limits of `size`, for screen readers (a focusable separator needs a value). */
  min: number;
  max: number;
}

/** A draggable divider. Keyboard: arrow keys resize by 16 px. */
export function Splitter({ orientation, size, direction, onResize, label, min, max }: SplitterProps) {
  const drag = useRef<{ start: number; size: number } | null>(null);
  const vertical = orientation === "vertical";

  return (
    <div
      className={`splitter splitter--${orientation}`}
      role="separator"
      aria-orientation={orientation}
      aria-label={label}
      aria-valuenow={size}
      aria-valuemin={min}
      aria-valuemax={max}
      tabIndex={0}
      onPointerDown={(e) => {
        e.currentTarget.setPointerCapture(e.pointerId);
        drag.current = { start: vertical ? e.clientX : e.clientY, size };
      }}
      onPointerMove={(e) => {
        if (!drag.current) return;
        const delta = (vertical ? e.clientX : e.clientY) - drag.current.start;
        onResize(drag.current.size + delta * direction);
      }}
      onPointerUp={() => {
        drag.current = null;
      }}
      onKeyDown={(e) => {
        const grow = vertical ? "ArrowRight" : "ArrowDown";
        const shrink = vertical ? "ArrowLeft" : "ArrowUp";
        if (e.key === grow) onResize(size + 16 * direction);
        else if (e.key === shrink) onResize(size - 16 * direction);
      }}
    />
  );
}
