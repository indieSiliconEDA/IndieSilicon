/** `value` 0..100; omit it for an indeterminate bar. The percentage is also printed. */
export function ProgressBar({ label, value }: { label: string; value?: number }) {
  const pct = value === undefined ? undefined : Math.min(100, Math.max(0, Math.round(value)));
  return (
    <div className="ui-progress">
      <div role="progressbar" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={pct} className={`ui-progress__track${pct === undefined ? " ui-progress__track--indeterminate" : ""}`}>
        <div className="ui-progress__fill" style={pct === undefined ? undefined : { width: `${pct}%` }} />
      </div>
      <span className="ui-progress__text">{pct === undefined ? "Working" : `${pct}%`}</span>
    </div>
  );
}
