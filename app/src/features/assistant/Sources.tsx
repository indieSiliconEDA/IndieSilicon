import { Button, Dialog, icons } from "../../ui/index.ts";
import { closeCitation, citationStore, openCitation, useSources } from "./api.ts";
import { useStore } from "../../core/store.ts";
import type { GuideSource } from "./types.ts";

/**
 * One `[source: path#anchor]` the model wrote. It links only when the target is one of the excerpts the guide
 * gave the model; anything else is shown as plain text, marked as not checked (the model may not invent pages).
 */
export function Citation({ target }: { target: string }) {
  const known = useSources().some((s) => s.url_or_path === target);
  if (!known) {
    return (
      <span className="asst-cite asst-cite--unknown" title="This page was not among the excerpts the assistant was given, so it is not linked.">
        [source: {target}]
      </span>
    );
  }
  return (
    <button type="button" className="asst-cite" onClick={() => openCitation(target)} title={`Show the excerpt from ${target}`}>
      [source: {target}]
    </button>
  );
}

/** The excerpts the answer was based on, as a disclosure at the end of the turn. */
export function SourcesUsed({ sources }: { sources: GuideSource[] }) {
  return (
    <details className="asst-sources">
      <summary>Sources used ({sources.length})</summary>
      <ul>
        {sources.map((s) => (
          <li key={s.url_or_path}>
            <button type="button" className="asst-cite" onClick={() => openCitation(s.url_or_path)}>
              {s.heading || s.url_or_path}
            </button>
            <span className="asst-muted"> {s.source === "project" ? "this project" : s.source}</span>
          </li>
        ))}
      </ul>
    </details>
  );
}

/** What a citation opens: the page, the heading and the excerpt the assistant was given. */
export function CitationDialog() {
  const hit = useStore(citationStore);
  return (
    <Dialog
      open={hit !== null}
      title={hit?.heading || "Source"}
      onClose={closeCitation}
      footer={
        <Button variant="primary" onClick={closeCitation}>
          Close
        </Button>
      }
    >
      {hit && (
        <div className="asst-cite-dialog">
          <p className="asst-muted">
            <icons.FileText size={12} aria-hidden="true" /> {hit.source === "project" ? "From this project's latest status and runs" : `Docs page ${hit.source}`} <span className="asst-mono">({hit.url_or_path})</span>
          </p>
          <pre className="asst-excerpt">{hit.text}</pre>
        </div>
      )}
    </Dialog>
  );
}
