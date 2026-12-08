// indie.toml can change outside the app's own forms: `indie pdk use` or `indie model use` in the
// terminal, another editor, a script. A cheap poll notices it; the project is read again and
// every listener (flow steps, PDK picker, assistant model) re-reads what it shows.

import { api } from "../../ipc/index.ts";
import { getProjectRoot, openProjectDir } from "./api.ts";

type Listener = () => void | Promise<void>;
const listeners = new Set<Listener>();

/** Called after indie.toml changed on disk and the project was read again. Returns an unsubscribe. */
export function onManifestChanged(cb: Listener): () => void {
  listeners.add(cb);
  return () => listeners.delete(cb);
}

let last: { root: string; text: string } | null = null;

/** Test helper. */
export function resetManifestWatch(): void {
  last = null;
}

/** One check. True when indie.toml differs from the last read of the same project (the first read only remembers it). */
export async function checkManifest(): Promise<boolean> {
  const root = getProjectRoot();
  if (!root) {
    last = null;
    return false;
  }
  let text: string;
  try {
    text = await api.readFile("indie.toml");
  } catch {
    return false;
  }
  if (getProjectRoot() !== root) return false;
  const changed = last !== null && last.root === root && last.text !== text;
  last = { root, text };
  if (!changed) return false;
  await openProjectDir(root);
  await Promise.all([...listeners].map((cb) => Promise.resolve(cb()).catch(() => undefined)));
  return true;
}

/** Starts the poll; returns the stop function. Skipped while the window is hidden. */
export function watchManifest(everyMs = 2000): () => void {
  let busy = false;
  const tick = () => {
    if (busy || document.hidden) return;
    busy = true;
    void checkManifest().finally(() => (busy = false));
  };
  tick();
  const timer = setInterval(tick, everyMs);
  return () => clearInterval(timer);
}
