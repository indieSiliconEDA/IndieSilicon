import type { ButtonHTMLAttributes, ReactNode } from "react";

import "./panel.css";

export type Tone = "ok" | "warn" | "error" | "info" | "muted";

/** A status bar button: an icon, the state in words, colour as a third cue. Real button, named by its text. */
export function StatusButton({ tone = "muted", icon, children, className, ...rest }: Omit<ButtonHTMLAttributes<HTMLButtonElement>, "type"> & { tone?: Tone; icon?: ReactNode; children: ReactNode }) {
  return (
    <button type="button" {...rest} className={`sb-item sb-item--${tone}${className ? ` ${className}` : ""}`}>
      {icon}
      {children}
    </button>
  );
}

/** The same look for an item that is not clickable. */
export function StatusText({ tone = "muted", icon, children, title }: { tone?: Tone; icon?: ReactNode; children: ReactNode; title?: string }) {
  return (
    <span className={`sb-item sb-item--${tone} sb-item--static`} title={title}>
      {icon}
      {children}
    </span>
  );
}
