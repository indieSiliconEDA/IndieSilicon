import { useState } from "react";

import type { TreeNode } from "../../ipc/index.ts";
import { Button, EmptyState, ProgressBar, icons } from "../../ui/index.ts";
import { useCoverageBadge } from "../coverage/api.ts";
import { openFile } from "../editor/api.ts";
import { Notice } from "../panel/Notice.tsx";
import { openNewProject, pickAndOpenProject, refreshTree, useProject } from "./api.ts";
import "./project.css";

/** Per-file line coverage (3E), shown only while coverage is switched on and the file has some. */
function CoverageBadge({ path }: { path: string }) {
  const badge = useCoverageBadge(path);
  if (!badge) return null;
  return <span className={`pt-row__cov${badge.pct >= 80 ? " pt-row__cov--good" : badge.pct < 50 ? " pt-row__cov--low" : ""}`}>{badge.text}</span>;
}

function TreeRows({ nodes, depth, expanded, toggle }: { nodes: TreeNode[]; depth: number; expanded: Set<string>; toggle: (path: string) => void }) {
  return (
    <>
      {nodes.map((n) => {
        const isDir = n.kind === "dir";
        const open = expanded.has(n.path);
        const Icon = isDir ? (open ? icons.FolderOpen : icons.Folder) : icons.File;
        return (
          <div key={n.path}>
            <button type="button" className="pt-row" style={{ paddingLeft: 8 + depth * 14 }} aria-expanded={isDir ? open : undefined} onClick={() => (isDir ? toggle(n.path) : void openFile(n.path))} title={n.path}>
              <span className="pt-row__chev">{isDir ? open ? <icons.ChevronDown size={12} aria-hidden="true" /> : <icons.ChevronRight size={12} aria-hidden="true" /> : null}</span>
              <Icon size={14} aria-hidden="true" className={isDir ? "pt-row__dir" : "pt-row__file"} />
              <span className="pt-row__name">{n.name}</span>
              {!isDir && <CoverageBadge path={n.path} />}
            </button>
            {isDir && open && n.children && <TreeRows nodes={n.children} depth={depth + 1} expanded={expanded} toggle={toggle} />}
          </div>
        );
      })}
    </>
  );
}

export function ProjectSideBar() {
  const { info, tree, loading, error } = useProject();
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set());

  const toggle = (path: string) =>
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });

  if (!info) {
    return (
      <div className="pv pf">
        <div className="pv__head">
          <h2 className="pv__title">Explorer</h2>
        </div>
        {loading && (
          <div className="pv__pad">
            <ProgressBar label="Opening project" />
          </div>
        )}
        <EmptyState
          icon={<icons.FolderOpen size={28} aria-hidden="true" />}
          title="No project open."
          hint="Open a folder that has an indie.toml, or start a new project from a template."
          action={
            <div className="pt-actions">
              <Button variant="primary" disabled={loading} onClick={() => void pickAndOpenProject()}>
                Open project folder
              </Button>
              <Button onClick={openNewProject}>
                <icons.Plus size={14} aria-hidden="true" /> New project
              </Button>
            </div>
          }
        />
        {error && (
          <div className="pv__pad">
            <Notice kind="error" title="The project could not be opened." next="Check that the folder has an indie.toml, then try again.">
              {error}
            </Notice>
          </div>
        )}
      </div>
    );
  }

  return (
    <div className="pv pf">
      <div className="pv__head">
        <h2 className="pv__title" title={info.root}>
          {info.name}
        </h2>
        <Button variant="icon" label="Refresh file tree" onClick={() => void refreshTree()}>
          <icons.RefreshCw size={14} aria-hidden="true" />
        </Button>
        <Button variant="icon" label="Open another project" onClick={() => void pickAndOpenProject()}>
          <icons.FolderOpen size={14} aria-hidden="true" />
        </Button>
      </div>
      {loading && (
        <div className="pv__pad">
          <ProgressBar label="Reading the file tree" />
        </div>
      )}
      {error && (
        <div className="pv__pad">
          <Notice kind="error" title="The file tree could not be read." next="Refresh the tree, or open the project again." action={<Button onClick={() => void refreshTree()}>Refresh file tree</Button>}>
            {error}
          </Notice>
        </div>
      )}
      {tree.length === 0 && !loading && !error ? (
        <EmptyState icon={<icons.Folder size={28} aria-hidden="true" />} title="This project has no files yet." hint="Add a Verilog file to the folder, then refresh the tree." action={<Button onClick={() => void refreshTree()}>Refresh file tree</Button>} />
      ) : (
        <div className="pt-tree">
          <TreeRows nodes={tree} depth={0} expanded={expanded} toggle={toggle} />
        </div>
      )}
    </div>
  );
}
