// Status bar items: the language server's state (click to retry) and the format-on-save switch.

import { useStore } from "../../../core/store.ts";
import { formatStore, setFormatOnSave } from "./format.ts";
import { lspStore, restartSession } from "./session.ts";
import { describeState } from "./statusText.ts";

export function LspStatus() {
  const state = useStore(lspStore);
  const d = describeState(state);
  if (!d.text) return null;
  return (
    <button type="button" className={`status-btn lsp-status--${d.tone}`} title={d.title} disabled={!d.retry} onClick={() => void restartSession()}>
      {d.text}
    </button>
  );
}

export function FormatStatus() {
  const { onSave, lastError } = useStore(formatStore);
  const title = lastError
    ? `${lastError}\n\nClick to turn format on save ${onSave ? "off" : "on"}.`
    : `Format on save is ${onSave ? "on" : "off"} (Verible). Click to turn it ${onSave ? "off" : "on"}. Format a file any time with Shift+Alt+F.`;
  return (
    <button type="button" className={`status-btn${lastError ? " lsp-status--warn" : ""}`} title={title} onClick={() => setFormatOnSave(!onSave)}>
      format on save: {onSave ? "on" : "off"}
      {lastError ? " (!)" : ""}
    </button>
  );
}
