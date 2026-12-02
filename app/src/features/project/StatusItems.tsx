import { icons } from "../../ui/index.ts";
import { StatusText } from "../panel/StatusButton.tsx";
import { useProject } from "./api.ts";

export function ProjectStatus() {
  const { info, loading } = useProject();
  if (loading) return <StatusText icon={<icons.LoaderCircle size={12} aria-hidden="true" />}>Opening project...</StatusText>;
  if (!info) return <StatusText icon={<icons.FolderOpen size={12} aria-hidden="true" />}>No project</StatusText>;
  return (
    <StatusText title={info.root} tone="info" icon={<icons.FolderOpen size={12} aria-hidden="true" />}>
      {info.name} <span className="sb-sub">({info.top})</span>
    </StatusText>
  );
}

/** Backends that are optional, and what is lost without them. Everything else (native, WSL) is required: red. */
const OPTIONAL_BACKENDS: Record<string, string> = { docker: "no container runs" };

export function BackendsStatus() {
  const { info } = useProject();
  if (!info) return null;
  return (
    <span className="sb-group" title="Execution backends. Open Doctor for tool details.">
      {info.backends.map((b) => {
        const lost = OPTIONAL_BACKENDS[b.label];
        const tone = b.available ? "ok" : lost ? "warn" : "error";
        return (
          <StatusText key={b.label} tone={tone} title={!b.available && lost ? `${b.label} is optional. Without it: ${lost}.` : undefined} icon={b.available ? <icons.CircleCheck size={12} aria-hidden="true" /> : lost ? <icons.TriangleAlert size={12} aria-hidden="true" /> : <icons.CircleX size={12} aria-hidden="true" />}>
            {b.label} {b.available ? "ok" : lost ? `unavailable (${lost})` : "unavailable"}
          </StatusText>
        );
      })}
    </span>
  );
}
