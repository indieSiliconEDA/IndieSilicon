// Block-level Markdown parsing for streamed assistant text. Pure, so it is tested without React.
// An unterminated code fence is reported as `open`, so text looks right while it streams.

export type Block =
  | { type: "paragraph"; text: string }
  | { type: "heading"; level: number; text: string }
  | { type: "code"; lang: string; text: string; open: boolean }
  | { type: "list"; ordered: boolean; items: string[] }
  | { type: "quote"; text: string }
  | { type: "table"; align: Align[]; head: string[]; rows: string[][] };

export type Align = "left" | "center" | "right" | null;

const FENCE = /^\s*```\s*([\w+-]*)\s*$/;
const HEADING = /^(#{1,4})\s+(.*)$/;
const BULLET = /^\s*[-*+]\s+(.*)$/;
const NUMBERED = /^\s*\d+[.)]\s+(.*)$/;
const QUOTE = /^\s*>\s?(.*)$/;
// GFM: any number of dashes per column; a pipe is required so a lone "---" stays text.
const TABLE_SEP = /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/;

/** The cells of a `| a | b |` row. `\|` is a literal pipe. shortcut: a pipe inside `code` still
 * splits the cell; write it as `\|` (GitHub has the same rule). */
function cells(line: string): string[] {
  const t = line.trim().replace(/^\|/, "").replace(/(?<!\\)\|$/, "");
  return t.split(/(?<!\\)\|/).map((c) => c.trim().replace(/\\\|/g, "|"));
}

export function parseMarkdown(source: string): Block[] {
  const lines = source.replace(/\r\n/g, "\n").split("\n");
  const blocks: Block[] = [];
  let i = 0;
  let para: string[] = [];
  const flush = () => {
    if (para.length > 0) blocks.push({ type: "paragraph", text: para.join(" ") });
    para = [];
  };

  while (i < lines.length) {
    const line = lines[i]!;
    const fence = FENCE.exec(line);
    if (fence) {
      flush();
      const body: string[] = [];
      i++;
      let closed = false;
      while (i < lines.length) {
        if (FENCE.test(lines[i]!) && /^\s*```\s*$/.test(lines[i]!)) {
          closed = true;
          i++;
          break;
        }
        body.push(lines[i]!);
        i++;
      }
      blocks.push({ type: "code", lang: fence[1] ?? "", text: body.join("\n"), open: !closed });
      continue;
    }
    if (line.trim() === "") {
      flush();
      i++;
      continue;
    }
    const heading = HEADING.exec(line);
    if (heading) {
      flush();
      blocks.push({ type: "heading", level: heading[1]!.length, text: heading[2]! });
      i++;
      continue;
    }
    const bullet = BULLET.exec(line);
    const numbered = bullet ? null : NUMBERED.exec(line);
    if (bullet || numbered) {
      flush();
      const ordered = !bullet;
      const items: string[] = [];
      while (i < lines.length) {
        const m = (ordered ? NUMBERED : BULLET).exec(lines[i]!);
        if (!m) break;
        items.push(m[1]!);
        i++;
      }
      blocks.push({ type: "list", ordered, items });
      continue;
    }
    if (line.includes("|") && i + 1 < lines.length && lines[i + 1]!.includes("|") && TABLE_SEP.test(lines[i + 1]!)) {
      flush();
      const head = cells(line);
      const align: Align[] = cells(lines[i + 1]!).map((c) =>
        c.startsWith(":") && c.endsWith(":") ? "center" : c.endsWith(":") ? "right" : c.startsWith(":") ? "left" : null,
      );
      i += 2;
      const rows: string[][] = [];
      while (i < lines.length && lines[i]!.trim() !== "" && lines[i]!.includes("|")) {
        const r = cells(lines[i]!);
        rows.push(head.map((_, k) => r[k] ?? ""));
        i++;
      }
      blocks.push({ type: "table", align: head.map((_, k) => align[k] ?? null), head, rows });
      continue;
    }
    if (QUOTE.test(line)) {
      flush();
      const quoted: string[] = [];
      while (i < lines.length && QUOTE.test(lines[i]!)) {
        quoted.push(QUOTE.exec(lines[i]!)![1]!);
        i++;
      }
      blocks.push({ type: "quote", text: quoted.join(" ") });
      continue;
    }
    para.push(line.trim());
    i++;
  }
  flush();
  return blocks;
}
