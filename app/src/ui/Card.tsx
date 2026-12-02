import { useId } from "react";
import type { ReactNode } from "react";

export function Card({ title, actions, children }: { title?: string; actions?: ReactNode; children: ReactNode }) {
  const id = useId();
  return (
    <section className="ui-card" aria-labelledby={title ? id : undefined}>
      {(title || actions) && (
        <header className="ui-card__head">
          {title && (
            <h3 id={id} className="ui-card__title">
              {title}
            </h3>
          )}
          {actions && <div className="ui-card__actions">{actions}</div>}
        </header>
      )}
      <div className="ui-card__body">{children}</div>
    </section>
  );
}
