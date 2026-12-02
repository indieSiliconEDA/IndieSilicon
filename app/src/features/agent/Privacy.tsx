import { useEffect, useState } from "react";

import { Notice } from "../panel/Notice.tsx";
import { previewRequest, useAgent, useDraft } from "./api.ts";
import type { RequestPreview } from "./types.ts";

type Body = { model?: string; messages?: unknown[]; tools?: unknown[] };

/**
 * "What will be sent?": the exact request the next message would produce, built by the same
 * code that sends it, with the key replaced by a placeholder. Nothing leaves the machine
 * until Send is pressed.
 */
export function PrivacyPreview() {
  const draft = useDraft();
  const items = useAgent((s) => s.items.length);
  const busy = useAgent((s) => s.busy);
  const [preview, setPreview] = useState<RequestPreview | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    // Debounce typing; also refresh when the conversation (and so the history) changes.
    const timer = setTimeout(() => {
      previewRequest(draft).then(
        (p) => {
          if (!live) return;
          setPreview(p);
          setError(null);
        },
        (e: unknown) => {
          if (live) setError(e instanceof Error ? e.message : String(e));
        },
      );
    }, 250);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [draft, items, busy]);

  if (error) return <Notice kind="error" title="The request preview could not be built." next="Check that a project is open and the assistant is configured, then try again.">{error}</Notice>;
  if (!preview) return <div className="agent-privacy agent-muted">Building the request...</div>;
  const body = (preview.request.body ?? {}) as Body;
  let host = preview.request.url;
  try {
    host = new URL(preview.request.url).host;
  } catch {
    /* show the raw url */
  }
  return (
    <div className="agent-privacy" data-testid="privacy-preview">
      <div className="agent-privacy__sum">
        Sent to <strong>{host}</strong> when you press Send: model <span className="agent-mono">{body.model}</span>,{" "}
        {(body.messages?.length ?? 0)} message{body.messages?.length === 1 ? "" : "s"}, {body.tools?.length ?? 0} tools. The API key is read by the app
        backend and never shown here (<span className="agent-mono">x-api-key: {preview.request.headers["x-api-key"]}</span>).
      </div>
      {preview.context && (
        <>
          <div className="agent-tool__label">Project context added to your message</div>
          <pre className="agent-tool__pre">{preview.context}</pre>
        </>
      )}
      <details>
        <summary>Full request body</summary>
        <pre className="agent-tool__pre agent-privacy__json">{JSON.stringify(preview.request.body, null, 2)}</pre>
      </details>
    </div>
  );
}
