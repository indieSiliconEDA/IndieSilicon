// Pure helpers of the field inputs.

import type { VarType } from "./types.ts";

/** `optional` only says null is allowed; TOML has no null, so the form edits the inner type. */
export function baseType(t: VarType): VarType {
  return typeof t === "object" && "optional" in t ? baseType(t.optional) : t;
}

type Parsed = { value: unknown } | { error: string };

/** Text -> value for the text-like inputs. `value: undefined` = back to the default. */
export function parseText(type: VarType, text: string): Parsed {
  const t = text.trim();
  if (t === "") return { value: undefined };
  if (type === "string" || type === "path") return { value: text };
  if (type === "int" || type === "number") {
    const n = Number(t);
    if (!Number.isFinite(n)) return { error: "Not a number" };
    if (type === "int" && !Number.isInteger(n)) return { error: "Needs a whole number" };
    return { value: n };
  }
  try {
    return { value: JSON.parse(t) };
  } catch {
    return { error: 'Not valid JSON, for example [0, 0, 100, 100] or "text"' };
  }
}

export function show(value: unknown): string {
  if (value === undefined || value === null) return "";
  return typeof value === "string" ? value : typeof value === "number" ? String(value) : JSON.stringify(value);
}
