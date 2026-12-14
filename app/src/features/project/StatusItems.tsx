import { icons } from "../../ui/index.ts";
import { StatusText } from "../panel/StatusButton.tsx";
import { useProject } from "./api.ts";

export function ProjectStatus() {
  const { info, loading } = useProject();
  if (loading) return <StatusText icon={<icons.LoaderCircle size={12} aria-hidden="true" />}>Opening project...</StatusText>;
  if (!info) return <StatusText icon={<icons.FolderOpen size={12} aria-hidden="true" />}>No project</StatusText>;
  return (
    <StatusText title={info.engine ? `In the engine: ${info.engine.distro}:${info.engine.path}` : info.root} tone="info" icon={<icons.FolderOpen size={12} aria-hidden="true" />}>
      {info.name} <span className="sb-sub">({info.top})</span>
      {info.engine && <span className="sb-sub"> {info.engine.path} ({info.engine.distro})</span>}
    </StatusText>
  );
}

/** Optional backends (the engine runs in WSL, so Docker is not needed). A missing one is not shown; Doctor lists it. */
const optional = (label: string): boolean => label.startsWith("docker");

export function BackendsStatus() {
  const { info } = useProject();
  if (!info) return null;
  return (
    <span className="sb-group" title="Execution backends. Open Doctor for tool details.">
      {info.backends
        .filter((b) => b.available || !optional(b.label))
        .map((b) => (
          <StatusText key={b.label} tone={b.available ? "ok" : "error"} icon={b.available ? <icons.CircleCheck size={12} aria-hidden="true" /> : <icons.CircleX size={12} aria-hidden="true" />}>
            {b.label} {b.available ? "ok" : "unavailable"}
          </StatusText>
        ))}
    </span>
  );
}
