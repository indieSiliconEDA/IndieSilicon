import { useEffect, useState } from "react";

import { useStore } from "../../core/store.ts";
import { Button, Card, icons } from "../../ui/index.ts";
import { Notice } from "../panel/Notice.tsx";
import { clearKey, keyStore, refreshKeyStatus, saveKey } from "./api.ts";

/**
 * The API key. It is typed here and sent to the Rust side, which stores it in the OS keychain
 * (the same entry as `indie auth login`). Nothing ever sends it back: this component only
 * learns whether a key exists and where it comes from.
 */
export function KeySection() {
  const { status, busy, message } = useStore(keyStore);
  const [draft, setDraft] = useState("");

  useEffect(() => {
    void refreshKeyStatus();
  }, []);

  async function save() {
    if (await saveKey(draft)) setDraft("");
  }

  const where =
    status?.source === "environment"
      ? "A key is set in the ANTHROPIC_API_KEY environment variable (it takes precedence over the keychain)."
      : status?.source === "keychain"
        ? "A key is stored in your OS keychain."
        : "No key is configured.";

  return (
    <Card title="Anthropic API key">
      <p className="pf-hint settings__privacy">
        The AI assistant uses your own key. It is stored in the OS keychain (the same entry <span className="pf-mono">indie auth login</span> uses), is never written to a
        file, and is never shown again after you save it.
      </p>
      <div className="settings__keystate">
        {status?.has_key ? <icons.CircleCheck size={14} className="settings__ok" aria-hidden="true" /> : <icons.Info size={14} aria-hidden="true" />}
        <p data-testid="key-status">{status === null ? "Checking..." : where}</p>
      </div>
      {status?.error && (
        <Notice kind="error" title="The keychain could not be read." next="Check that your OS keychain is unlocked, then try again.">
          {status.error}
        </Notice>
      )}
      <div className="settings__row">
        <input
          type="password"
          aria-label="API key"
          placeholder="sk-ant-..."
          autoComplete="off"
          spellCheck={false}
          value={draft}
          disabled={busy}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") void save();
          }}
        />
        <Button variant="primary" disabled={busy || draft.trim() === ""} onClick={() => void save()}>
          Save key
        </Button>
        <Button disabled={busy || !(status?.source === "keychain" || status?.error)} onClick={() => void clearKey()}>
          Clear key
        </Button>
      </div>
      {message && (
        <Notice kind={message.kind === "ok" ? "ok" : "error"} role="status" title={message.text} next={message.kind === "ok" ? undefined : "Check the key and try again."} />
      )}
    </Card>
  );
}
