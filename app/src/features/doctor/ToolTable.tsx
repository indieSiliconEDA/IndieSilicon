import type { BackendStatus, ToolStatus } from "../../ipc/types.ts";
import { StatusPill } from "../../ui/index.ts";
import "./doctor.css";

/** The fix for a missing tool. The doctor report has no per-tool install text, so this names the two things that always apply. */
export const MISSING_HINT = "Install it, or add the folder that holds it under Settings, Tools and backends, Extra tool directories.";

export function BackendList({ backends, testId }: { backends: BackendStatus[]; testId?: string }) {
  return (
    <ul className="doc-backends" data-testid={testId}>
      {backends.map((b) => (
        <li key={b.label}>
          <span className="doc-mono">{b.label}</span>
          <StatusPill status={b.available ? "ok" : "error"}>{b.available ? "available" : "unavailable"}</StatusPill>
        </li>
      ))}
    </ul>
  );
}

/** Tools with a state icon and word, the version found, and the next step for what is missing. `full` adds stage and purpose. */
export function ToolTable({ tools, full = false }: { tools: ToolStatus[]; full?: boolean }) {
  return (
    <table className="doc-table">
      <thead>
        <tr>
          <th scope="col">Status</th>
          <th scope="col">Tool</th>
          {full && <th scope="col">Stage</th>}
          <th scope="col">Backend</th>
          <th scope="col">Version</th>
          {full && <th scope="col">Purpose</th>}
        </tr>
      </thead>
      <tbody>
        {tools.map((t) => (
          <tr key={t.name} className={t.found ? "" : "doc-table__missing"}>
            <td>
              <StatusPill status={t.found ? "ok" : "warn"}>{t.found ? "found" : "missing"}</StatusPill>
            </td>
            <td>
              <span className="doc-mono">{t.name}</span>
              {!t.found && <div className="doc-hint">{MISSING_HINT}</div>}
            </td>
            {full && <td>{t.stage}</td>}
            <td>{t.backend ?? ""}</td>
            <td className="doc-version" title={t.program}>
              {t.version ?? ""}
            </td>
            {full && (
              <td className="doc-purpose">
                {t.purpose}
                {t.phase > 2 ? ` (used from phase ${t.phase})` : ""}
              </td>
            )}
          </tr>
        ))}
      </tbody>
    </table>
  );
}
