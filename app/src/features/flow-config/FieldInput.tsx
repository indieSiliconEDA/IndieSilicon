// The input of one variable, by type. Typed text is kept locally and committed only when it parses,
// so half-typed numbers and JSON are not thrown away. An empty field means "the default".

import { useState } from "react";

import { baseType, parseText, show } from "./fieldtype.ts";
import type { VarSpec, VarType } from "./types.ts";

interface Props {
  spec: VarSpec;
  /** Undefined: not set in indie.toml, the default applies. */
  value: unknown;
  onChange: (value: unknown) => void;
  onReset: () => void;
  id: string;
  describedBy?: string;
}

export function FieldInput({ spec, value, onChange, onReset, id, describedBy }: Props) {
  const type = baseType(spec.type);
  const common = { id, "aria-describedby": describedBy, "aria-label": spec.name };

  if (type === "bool") {
    const checked = typeof value === "boolean" ? value : spec.default === true;
    return <input type="checkbox" className="vw-check" {...common} checked={checked} onChange={(e) => onChange(e.target.checked)} />;
  }
  if (typeof type === "object" && "enum" in type) {
    return (
      <select className="vw-input fc-input" {...common} value={typeof value === "string" ? value : ""} onChange={(e) => (e.target.value === "" ? onReset() : onChange(e.target.value))}>
        <option value="">{spec.default === null ? "(default)" : `${show(spec.default)} (default)`}</option>
        {type.enum.map((n) => (
          <option key={n} value={n}>
            {n}
          </option>
        ))}
      </select>
    );
  }
  return <TextField spec={spec} type={type} value={value} onChange={onChange} onReset={onReset} {...common} />;
}

function TextField({ spec, type, value, onChange, onReset, ...common }: Props & { type: VarType }) {
  const [text, setText] = useState(show(value));
  const [error, setError] = useState<string | null>(null);
  // Follow the working copy when it changes from outside (reset, discard, save). Setting state while
  // rendering is React's pattern for "state derived from a changed prop".
  const [seen, setSeen] = useState(value);
  if (JSON.stringify(seen) !== JSON.stringify(value)) {
    setSeen(value);
    const parsed = parseText(type, text);
    if (!("value" in parsed) || JSON.stringify(parsed.value) !== JSON.stringify(value)) {
      setText(show(value));
      setError(null);
    }
  }

  const numeric = type === "int" || type === "number";
  return (
    <>
      <input
        className="vw-input fc-input"
        type="text"
        inputMode={numeric ? "decimal" : undefined}
        spellCheck={false}
        {...common}
        aria-invalid={error !== null}
        placeholder={spec.default === null ? "default" : show(spec.default)}
        value={text}
        onChange={(e) => {
          setText(e.target.value);
          const parsed = parseText(type, e.target.value);
          if ("error" in parsed) return setError(parsed.error);
          setError(null);
          if (parsed.value === undefined) onReset();
          else onChange(parsed.value);
        }}
      />
      {error && (
        <span className="fc-error" role="alert">
          {error}
        </span>
      )}
    </>
  );
}
