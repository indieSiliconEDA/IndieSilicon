// A small, safe Markdown renderer for streamed assistant text. It builds React elements (no
// `dangerouslySetInnerHTML`), so model output can never inject markup. Supported: paragraphs,
// headings, fenced code, bullet and numbered lists, block quotes, `code`, **bold**, *italic*
// and links (shown as text; the webview must never navigate away, so they are not clickable).
// An unterminated code fence renders as code, so text looks right while it streams.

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
              <pre key={key} className="md-code" data-lang={b.lang || undefined}>
                <code>{b.text}</code>
              </pre>
            );
          case "list": {
            const items = b.items.map((it, j) => <li key={`${key}-${j}`}>{renderInline(it, `${key}-${j}-`)}</li>);
            return b.ordered ? <ol key={key}>{items}</ol> : <ul key={key}>{items}</ul>;
          }
          case "quote":
            return <blockquote key={key}>{renderInline(b.text, key)}</blockquote>;
        }
      })}
    </div>
  );
}
