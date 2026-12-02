import { runCommand } from "../core/registry.ts";

/** Starts a command; commands report their own errors, so a thrown or rejected one is logged and must not break the shell. */
export function runSafely(id: string): void {
  const failed = (e: unknown) => console.error(`command '${id}' failed`, e);
  try {
    void Promise.resolve(runCommand(id)).catch(failed);
  } catch (e) {
    failed(e);
  }
}
