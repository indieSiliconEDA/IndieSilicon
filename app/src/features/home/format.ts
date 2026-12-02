export const DASH = "—";

/** `2026-11-26T10:00:01+00:00` -> `2026-11-26 10:00` (the core writes it in local time). */
export const when = (iso: string | null | undefined): string => (iso ? iso.slice(0, 16).replace("T", " ") : DASH);
