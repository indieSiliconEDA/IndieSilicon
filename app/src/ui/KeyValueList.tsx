import type { ReactNode } from "react";

export function KeyValueList({ items }: { items: { label: string; value: ReactNode }[] }) {
  return (
    <dl className="ui-kv">
      {items.map((it) => (
        <div key={it.label} className="ui-kv__row">
          <dt>{it.label}</dt>
          <dd>{it.value}</dd>
        </div>
      ))}
    </dl>
  );
}
