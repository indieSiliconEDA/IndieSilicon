import { CircleAlert, CircleCheck, CircleX, GraduationCap, Info, Minus } from "lucide-react";
import type { ReactNode } from "react";

export type Status = "ok" | "warn" | "error" | "info" | "learning" | "neutral";

const ICON = { ok: CircleCheck, warn: CircleAlert, error: CircleX, info: Info, learning: GraduationCap, neutral: Minus };

/** The state is carried by the icon shape and the text, never by colour alone. */
export function StatusPill({ status, children }: { status: Status; children: ReactNode }) {
  const Icon = ICON[status];
  return (
    <span className={`ui-pill ui-pill--${status}`}>
      <Icon size={12} strokeWidth={2.25} aria-hidden="true" />
      {children}
    </span>
  );
}
