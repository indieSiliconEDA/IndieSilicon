/** A unified diff as text: the `+` and `-` stay in the line, so colour is a third cue, not the only one. */
export function UnifiedDiff({ path, diff }: { path: string; diff: string }) {
  const lines = diff.replace(/\r\n/g, "\n").replace(/\n$/, "").split("\n");
  return (
    // Focusable so the keyboard can scroll a long diff (a scrollable region needs it).
    <pre className="asst-diff" tabIndex={0} aria-label={`Changes to ${path}`}>
      {lines.map((l, i) => {
        const kind = l.startsWith("+++") || l.startsWith("---") ? "head" : l.startsWith("+") ? "add" : l.startsWith("-") ? "del" : l.startsWith("@@") ? "hunk" : "ctx";
        return (
          // The diff is fixed text: index keys are stable.
          <span key={i} className={`asst-diff__line asst-diff__line--${kind}`}>
            {l || " "}
            {"\n"}
          </span>
        );
      })}
    </pre>
  );
}
