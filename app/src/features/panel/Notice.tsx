import "./panel.css";

import type { ReactNode } from "react";

import { icons } from "../../ui/index.ts";

export type NoticeKind = "error" | "warn" | "ok" | "info";

const ICON = { error: icons.CircleX, warn: icons.CircleAlert, ok: icons.CircleCheck, info: icons.Info };
const WORD: Record<NoticeKind, string> = { error: "Error", warn: "Warning", ok: "Done", info: "Note" };

/**
 * A message with a state icon and a word (never colour alone). Errors announce themselves (role alert);
 * the rest are polite status messages. `next` is the plain-English next step, `action` a button for it.
 */
export function Notice({ kind, title, children, next, action, role }: { kind: NoticeKind; title?: string; children?: ReactNode; next?: string; action?: ReactNode; role?: "alert" | "status" | "note" }) {
  const Icon = ICON[kind];
  return (
    <div className={`pn pn--${kind}`} role={role ?? (kind === "error" ? "alert" : "status")}>
      <Icon size={16} aria-hidden="true" className="pn__icon" />
      <div className="pn__body">
        <p className="pn__title">
          <span className="pn__word">{WORD[kind]}: </span>
          {title}
        </p>
        {children && <div className="pn__text">{children}</div>}
        {next && <p className="pn__next">{next}</p>}
        {action && <div className="pn__action">{action}</div>}
      </div>
    </div>
  );
}
