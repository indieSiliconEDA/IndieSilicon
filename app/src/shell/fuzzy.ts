/** Subsequence match, case-insensitive. Higher is better; -1 means no match. */
export function fuzzyScore(query: string, text: string): number {
  const q = query.toLowerCase().replace(/\s+/g, "");
  const t = text.toLowerCase();
  let score = 0;
  let at = -1;
  for (const ch of q) {
    const next = t.indexOf(ch, at + 1);
    if (next < 0) return -1;
    score += next === at + 1 ? 3 : 1; // consecutive letters
    if (next === 0 || " ./:-".includes(t[next - 1]!)) score += 2; // word start
    at = next;
  }
  return score - Math.floor(t.length / 20);
}

/** Items that match, best first (ties keep their order). An empty query keeps everything. */
export function fuzzyFilter<T>(items: T[], query: string, text: (item: T) => string): T[] {
  if (!query.trim()) return items;
  return items
    .map((item, i) => ({ item, i, score: fuzzyScore(query, text(item)) }))
    .filter((x) => x.score >= 0)
    .sort((a, b) => b.score - a.score || a.i - b.i)
    .map((x) => x.item);
}
