// A small, safe Markdown renderer for streamed assistant text. It builds React elements (no
// `dangerouslySetInnerHTML`), so model output can never inject markup. Supported: paragraphs,
// headings, fenced code, bullet and numbered lists, block quotes, tables, `code`, **bold**, *italic*
// and links (shown as text; the webview must never navigate away, so they are not clickable).
// An unterminated code fence renders as code, so text looks right while it streams.

import { useState } from "react";
import type { ReactNode } from "react";

import { Citation } from "../assistant/Sources.tsx";
import { parseMarkdown } from "./markdown.ts";

const INLINE = /(\[source: [^\]\n]+\]|`[^`\n]+`|\*\*[^*\n]+\*\*|\*[^*\s][^*\n]*\*|\[[^\]\n]+\]\([^)\n]+\))/;

function renderInline(text: string, keyPrefix = "i"): ReactNode[] {
  const out: ReactNode[] = [];
  let rest = text;
  let n = 0;
  while (rest.length > 0) {
    const m = INLINE.exec(rest);
    if (!m) {
      out.push(rest);
      break;
    }
    if (m.index > 0) out.push(rest.slice(0, m.index));
    const tok = m[0];
    const key = `${keyPrefix}${n++}`;
    if (tok.startsWith("[source: ")) {
      // The guide's citation: a link only when the page is one the model was given.
      out.push(<Citation key={key} target={tok.slice(9, -1).trim()} />);
    } else if (tok.startsWith("`")) {
      out.push(<code key={key}>{tok.slice(1, -1)}</code>);
    } else if (tok.startsWith("**")) {
      out.push(<strong key={key}>{renderInline(tok.slice(2, -2), key)}</strong>);
    } else if (tok.startsWith("*")) {
      out.push(<em key={key}>{renderInline(tok.slice(1, -1), key)}</em>);
    } else {
      const link = /^\[([^\]]+)\]\(([^)]+)\)$/.exec(tok)!;
      out.push(
        <span key={key} className="md-link" title={link[2]}>
          {link[1]}
        </span>,
      );
    }
    rest = rest.slice(m.index + tok.length);
  }
  return out;
}

/** Copies the code of one block. The clipboard may be blocked (then the code stays selectable). */
function CopyButton({ text }: { text: string }) {
  const [done, setDone] = useState<"copied" | "failed" | null>(null);
  const copy = () => {
    const mark = (r: "copied" | "failed") => {
      setDone(r);
      setTimeout(() => setDone(null), 1500);
    };
    try {
      void navigator.clipboard.writeText(text).then(() => mark("copied"), () => mark("failed"));
    } catch {
      mark("failed");
    }
  };
  return (
    <button type="button" className="md-copy" onClick={copy} aria-label="Copy code" title="Copy this code">
      {done === "copied" ? "Copied" : done === "failed" ? "Copy failed" : "Copy"}
    </button>
  );
}

export function Markdown({ text }: { text: string }) {
  const blocks = parseMarkdown(text);
  return (
    <div className="md">
      {blocks.map((b, i) => {
        const key = `b${i}`;
        switch (b.type) {
          case "paragraph":
            return <p key={key}>{renderInline(b.text, key)}</p>;
          case "heading":
            return (
              <p key={key} className={`md-h md-h${b.level}`}>
                {renderInline(b.text, key)}
              </p>
            );
          case "code":
            return (
              <div key={key} className="md-codeblock">
                <CopyButton text={b.text} />
                <pre className="md-code" data-lang={b.lang || undefined}>
                  <code>{b.text}</code>
                </pre>
              </div>
            );
          case "list": {
            const items = b.items.map((it, j) => <li key={`${key}-${j}`}>{renderInline(it, `${key}-${j}-`)}</li>);
            return b.ordered ? <ol key={key}>{items}</ol> : <ul key={key}>{items}</ul>;
          }
          case "quote":
            return <blockquote key={key}>{renderInline(b.text, key)}</blockquote>;
          case "table":
            return (
              <div key={key} className="md-table-wrap">
                <table className="md-table">
                  <thead>
                    <tr>
                      {b.head.map((c, j) => (
                        <th key={j} style={{ textAlign: b.align[j] ?? undefined }}>
                          {renderInline(c, `${key}-h${j}-`)}
                        </th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {b.rows.map((r, ri) => (
                      <tr key={ri}>
                        {r.map((c, j) => (
                          <td key={j} style={{ textAlign: b.align[j] ?? undefined }}>
                            {renderInline(c, `${key}-${ri}-${j}-`)}
                          </td>
                        ))}
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            );
        }
      })}
    </div>
  );
}
