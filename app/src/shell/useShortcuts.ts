import { useEffect } from "react";

import { openDialog } from "../core/dialogs.ts";
import { setStage } from "../core/layout.ts";
import { STAGES } from "../core/stages.ts";

/** Ctrl+K opens the palette; Alt+1..5 switch stage. */
export function useShortcuts(): void {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // A handler that already took the key (Monaco's Ctrl+K chords) keeps it.
      if (e.defaultPrevented) return;
      const target = e.target instanceof Element ? e.target : null;
      if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "k") {
        if (target?.closest(".xterm")) return; // Ctrl+K belongs to the shell in the terminal
        e.preventDefault();
        openDialog("palette");
        return;
      }
      const digit = /^Digit([1-5])$/.exec(e.code)?.[1];
      if (digit && e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey) {
        e.preventDefault();
        setStage(STAGES[Number(digit) - 1]!.id);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}
