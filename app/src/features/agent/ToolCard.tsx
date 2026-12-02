import { useState } from "react";

import { icons } from "../../ui/index.ts";
import type { ToolItem, ToolStatus } from "./chat.ts";
import { formatDuration, summarizeInput } from "./toolFormat.ts";

const STATUS_LABEL: Record<ToolStatus, string> = {
  running: "running",
  ok: "done",
  failed: "reported a failure",
  error: "error",
  cancelled: "stopped",
};

/** A state icon beside the word, so the status never relies on colour. */
const STATUS_ICON = {
  running: icons.LoaderCircle,
  ok: icons.CircleCheck,
  failed: icons.CircleAlert,
  error: icons.CircleX,
  cancelled: icons.CircleSlash,
} as const;

const MAX_SHOWN = 6000;

function pretty(input: unknown): string {
  try {
    return JSON.stringify(input, null, 2) ?? "";
  } catch {
    return String(input);
  }
}

/** A collapsible record of one tool call: name, input, result, duration. */
export function ToolCard({ tool }: { tool: ToolItem }) {
  const [open, setOpen] = useState(false);
  const hint = summarizeInput(tool.input);
  const output = tool.output ?? "";
  const clipped = output.length > MAX_SHOWN;
  const StatusIcon = STATUS_ICON[tool.status];
  return (
    <div className={`agent-tool agent-tool--${tool.status}`}>
      <button type="button" className="agent-tool__head" aria-expanded={open} onClick={() => setOpen(!open)}>
        {open ? <icons.ChevronDown size={12} aria-hidden="true" /> : <icons.ChevronRight size={12} aria-hidden="true" />}
        <span className="agent-tool__name">{tool.name}</span>
        {hint && <span className="agent-tool__hint">{hint}</span>}
        <span className="agent-tool__meta">
          <StatusIcon size={12} aria-hidden="true" className={tool.status === "running" ? "agent-spin" : undefined} />
          {STATUS_LABEL[tool.status]}
          {tool.durationMs !== undefined && ` · ${formatDuration(tool.durationMs)}`}
        </span>
      </button>
      {open && (
        <div className="agent-tool__body">
          <div className="agent-tool__label">Input</div>
          <pre className="agent-tool__pre">{pretty(tool.input)}</pre>
          <div className="agent-tool__label">{tool.status === "error" ? "Error" : "Result"}</div>
          <pre className="agent-tool__pre">
            {tool.status === "running" ? "Waiting for the tool..." : clipped ? `${output.slice(0, MAX_SHOWN)}\n[${output.length - MAX_SHOWN} more characters not shown]` : output || "(empty)"}
          </pre>
        </div>
      )}
    </div>
  );
}
