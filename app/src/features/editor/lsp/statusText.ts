// What the language-server status item says, as plain data (tested without React).

import type { LspState } from "./session.ts";

export function describeState(s: LspState): { text: string; tone: "ok" | "warn" | "bad" | "dim"; title: string; retry: boolean } {
  const where = s.backend ? ` (${s.backend})` : "";
  switch (s.phase) {
    case "off":
      return { text: "", tone: "dim", title: "", retry: false };
    case "starting":
      return { text: "slang: starting", tone: "warn", title: "Starting slang-server and reading the project", retry: false };
    case "running":
      return {
        text: s.restarts > 0 ? `slang: ok (restarted ${s.restarts}x)` : "slang: ok",
        tone: "ok",
        title: `slang-server is running${where}. It checks your code as you type.`,
        retry: false,
      };
    case "restarting":
      return { text: "slang: restarting", tone: "warn", title: s.message ?? "slang-server crashed and is being restarted", retry: false };
    case "failed": {
      const log = s.log.length > 0 ? `\n\nLast server output:\n${s.log.join("\n")}` : "";
      return { text: "slang: stopped", tone: "bad", title: `${s.message ?? "slang-server stopped"}${log}\n\nClick to start it again.`, retry: true };
    }
    case "unavailable":
      return {
        text: "slang: unavailable (no live diagnostics)",
        tone: "warn", // optional tool: a warning, not a failure
        title: `${s.message ?? "slang-server could not start"}\n\nslang-server is optional. Without it there are no live diagnostics, hover or go to definition; lint and simulation still work (see Doctor). Click to try again.`,
        retry: true,
      };
  }
}
