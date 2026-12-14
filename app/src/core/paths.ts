// Path helpers for the UI. Rust sends absolute host paths (Windows or POSIX); diagnostics
// may use either slash style, and a Windows drive letter's case is not reliable.

/** Forward slashes, no `\\?\` prefix (`\\?\UNC\host\share` is `//host/share`), no trailing slash. */
export function normalizePath(p: string): string {
  let s = p.replace(/\\/g, "/");
  if (s.startsWith("//?/UNC/")) s = `//${s.slice(8)}`;
  else if (s.startsWith("//?/")) s = s.slice(4);
  if (s.length > 1 && s.endsWith("/")) s = s.slice(0, -1);
  return s;
}

function isAbsolute(p: string): boolean {
  return p.startsWith("/") || /^[a-zA-Z]:\//.test(p);
}

/** Stable identity of a file: normalised, and lower-cased on Windows drives. */
export function pathKey(p: string): string {
  const s = normalizePath(p);
  return /^[a-zA-Z]:\//.test(s) ? s.toLowerCase() : s;
}

/** Makes `file` absolute against `root` when it is relative. */
export function resolveAgainst(root: string, file: string): string {
  const f = normalizePath(file);
  if (isAbsolute(f)) return f;
  return normalizePath(root) + "/" + f.replace(/^\.\//, "");
}

export function baseName(p: string): string {
  const s = normalizePath(p);
  return s.slice(s.lastIndexOf("/") + 1);
}

/** `file` relative to `root` for display, or the normalised path when outside it. */
export function relativeTo(root: string, file: string): string {
  const r = pathKey(root);
  const f = normalizePath(file);
  if (pathKey(f).startsWith(r + "/")) return f.slice(r.length + 1);
  return f;
}
