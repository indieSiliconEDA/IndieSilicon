import { useEffect, useRef, useState } from "react";
import type { MouseEvent as ReactMouseEvent } from "react";

import type { TreeNode } from "../../ipc/index.ts";
import { Button, Dialog, EmptyState, ProgressBar, icons } from "../../ui/index.ts";
import { useCoverageBadge } from "../coverage/api.ts";
import { openFile } from "../editor/api.ts";
import { Notice } from "../panel/Notice.tsx";
import { createEntry, deleteEntry, openNewProject, parentOf, pickAndOpenProject, refreshTree, renameEntry, setTopModule, useMissingTops, useProject } from "./api.ts";
import "./project.css";

/** Per-file line coverage (3E), shown only while coverage is switched on and the file has some. */
function CoverageBadge({ path }: { path: string }) {
  const badge = useCoverageBadge(path);
  if (!badge) return null;
  return <span className={`pt-row__cov${badge.pct >= 80 ? " pt-row__cov--good" : badge.pct < 50 ? " pt-row__cov--low" : ""}`}>{badge.text}</span>;
}

/** What was right-clicked: a file, a folder, or the empty space (the project root). */
interface Target {
  path: string | null;
  name: string;
  isDir: boolean;
}

type Ask = { kind: "new-file"; dir: string } | { kind: "new-folder"; dir: string } | { kind: "rename"; target: Target } | { kind: "delete"; target: Target };

const isHdl = (name: string): boolean => /\.(v|sv)$/i.test(name);

/** The right-click menu: keyboard (arrows, Escape) and click-away close it. */
function ContextMenu({ at, items, onClose }: { at: { x: number; y: number }; items: { label: string; run: () => void }[]; onClose: () => void }) {
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    box.current?.querySelector<HTMLButtonElement>("button")?.focus();
    const away = (e: MouseEvent) => !box.current?.contains(e.target as Node) && onClose();
    document.addEventListener("mousedown", away);
    return () => document.removeEventListener("mousedown", away);
  }, [onClose]);
  const onKey = (e: React.KeyboardEvent) => {
    const list = [...(box.current?.querySelectorAll<HTMLButtonElement>("button") ?? [])];
    const i = list.indexOf(document.activeElement as HTMLButtonElement);
    if (e.key === "Escape" || e.key === "Tab") {
      e.preventDefault();
      onClose();
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      list[(i + (e.key === "ArrowDown" ? 1 : list.length - 1)) % list.length]?.focus();
    }
  };
  return (
    <div ref={box} role="menu" aria-label="File actions" className="ui-menu__list pt-ctx" style={{ left: at.x, top: at.y }} onKeyDown={onKey}>
      {items.map((it) => (
        <button
          key={it.label}
          type="button"
          role="menuitem"
          className="ui-menu__item"
          onClick={() => {
            onClose();
            it.run();
          }}
        >
          {it.label}
        </button>
      ))}
    </div>
  );
}

/** Asks for a name (new file, new folder, rename) or confirms a delete. */
function AskDialog({ ask, onClose, onError }: { ask: Ask; onClose: () => void; onError: (m: string) => void }) {
  const initial = ask.kind === "rename" ? ask.target.name : ask.kind === "new-file" ? "module.v" : ask.kind === "new-folder" ? "new_folder" : "";
  const [name, setName] = useState(initial);
  const [busy, setBusy] = useState(false);
  const title = { "new-file": "New file", "new-folder": "New folder", rename: "Rename", delete: "Delete" }[ask.kind];
  const go = async () => {
    setBusy(true);
    try {
      if (ask.kind === "new-file") {
        const path = await createEntry(ask.dir, name, false);
        void openFile(path);
      } else if (ask.kind === "new-folder") await createEntry(ask.dir, name, true);
      else if (ask.kind === "rename") await renameEntry(ask.target.path ?? "", name);
      else await deleteEntry(ask.target.path ?? "");
      onClose();
    } catch (e) {
      onError(e instanceof Error ? e.message : String(e));
      onClose();
    } finally {
      setBusy(false);
    }
  };
  const ok = ask.kind === "delete" || name.trim().length > 0;
  return (
    <Dialog
      open
      title={title}
      onClose={onClose}
      footer={
        <>
          <Button variant="primary" disabled={!ok || busy} onClick={() => void go()}>
            {ask.kind === "delete" ? "Delete" : ask.kind === "rename" ? "Rename" : "Create"}
          </Button>
          <Button onClick={onClose}>Cancel</Button>
        </>
      }
    >
      {ask.kind === "delete" ? (
        <p>
          Delete <strong>{ask.target.name}</strong>
          {ask.target.isDir ? " and everything in it" : ""}? This cannot be undone.
        </p>
      ) : (
        <form
          className="pf"
          onSubmit={(e) => {
            e.preventDefault();
            if (ok) void go();
          }}
        >
          <label>
            Name
            <input value={name} onChange={(e) => setName(e.target.value)} spellCheck={false} />
          </label>
        </form>
      )}
    </Dialog>
  );
}

function TreeRows({ nodes, depth, expanded, toggle, onMenu }: { nodes: TreeNode[]; depth: number; expanded: Set<string>; toggle: (path: string) => void; onMenu: (e: ReactMouseEvent, t: Target) => void }) {
  return (
    <>
      {nodes.map((n) => {
        const isDir = n.kind === "dir";
        const open = expanded.has(n.path);
        const Icon = isDir ? (open ? icons.FolderOpen : icons.Folder) : icons.File;
        return (
          <div key={n.path}>
            <button
              type="button"
              className="pt-row"
              style={{ paddingLeft: 8 + depth * 14 }}
              aria-expanded={isDir ? open : undefined}
              aria-haspopup="menu"
              onClick={() => (isDir ? toggle(n.path) : void openFile(n.path))}
              onContextMenu={(e) => onMenu(e, { path: n.path, name: n.name, isDir })}
              title={n.path}
            >
              <span className="pt-row__chev">{isDir ? open ? <icons.ChevronDown size={12} aria-hidden="true" /> : <icons.ChevronRight size={12} aria-hidden="true" /> : null}</span>
              <Icon size={14} aria-hidden="true" className={isDir ? "pt-row__dir" : "pt-row__file"} />
              <span className="pt-row__name">{n.name}</span>
              {!isDir && <CoverageBadge path={n.path} />}
            </button>
            {isDir && open && n.children && <TreeRows nodes={n.children} depth={depth + 1} expanded={expanded} toggle={toggle} onMenu={onMenu} />}
          </div>
        );
      })}
    </>
  );
}

export function ProjectSideBar() {
  const { info, tree, loading, error } = useProject();
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set());
  const [menu, setMenu] = useState<{ at: { x: number; y: number }; target: Target } | null>(null);
  const [ask, setAsk] = useState<Ask | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const missingTops = useMissingTops();

  const onMenu = (e: ReactMouseEvent, target: Target) => {
    e.preventDefault();
    e.stopPropagation();
    // Keyboard (Shift+F10 / Menu key) reports 0,0: place the menu at the row instead.
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    setMenu({ at: e.clientX || e.clientY ? { x: e.clientX, y: e.clientY } : { x: r.left + 24, y: r.bottom }, target });
  };
  const menuItems = (t: Target) => {
    const dir = t.path === null ? "" : t.isDir ? t.path : parentOf(t.path);
    const fail = (e: unknown) => setActionError(e instanceof Error ? e.message : String(e));
    const items = [
      { label: "New file...", run: () => setAsk({ kind: "new-file", dir }) },
      { label: "New folder...", run: () => setAsk({ kind: "new-folder", dir }) },
    ];
    if (t.path !== null) {
      items.push({ label: "Rename...", run: () => setAsk({ kind: "rename", target: t }) }, { label: "Delete...", run: () => setAsk({ kind: "delete", target: t }) });
      if (!t.isDir && isHdl(t.name)) {
        const p = t.path;
        items.push({ label: "Set as design top module", run: () => void setTopModule(p, "design").catch(fail) }, { label: "Set as testbench top module", run: () => void setTopModule(p, "testbench").catch(fail) });
      }
    }
    return items;
  };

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
        <h2 className="pv__title" title={info.engine ? `${info.engine.distro}:${info.engine.path}` : info.root}>
          {info.name}
          {info.engine && <span className="pv__where">{info.engine.path} ({info.engine.distro})</span>}
        </h2>
        <Button variant="icon" label="New file" onClick={() => setAsk({ kind: "new-file", dir: "rtl" })}>
          <icons.FilePlus size={14} aria-hidden="true" />
        </Button>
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
        <div className="pt-tree" onContextMenu={(e) => onMenu(e, { path: null, name: info.name, isDir: true })}>
          <TreeRows nodes={tree} depth={0} expanded={expanded} toggle={toggle} onMenu={onMenu} />
        </div>
      )}
      <p className="pt-tops" title="Right-click a Verilog file to change these. All files in the source folders are compiled together.">
        Design top: <span className="pt-mono">{info.top}</span>
        {info.sim_top ? (
          <>
            {" "}
            · Testbench: <span className="pt-mono">{info.sim_top}</span>
          </>
        ) : null}
      </p>
      {missingTops.map((m) => (
        <div className="pv__pad" key={m.role}>
          <Notice
            kind="warn"
            title={`The ${m.role} top "${m.name}" is not declared in any ${m.role} file.`}
            next={m.found.length ? "A module was renamed? Use the one it is called now:" : `Add a ${m.role} module, or fix the name in indie.toml.`}
            action={
              m.found.length ? (
                <>
                  {m.found.slice(0, 4).map((f) => (
                    <Button key={`${f.path}:${f.module}`} title={f.path} onClick={() => void setTopModule(f.path, m.role, f.module).catch((e: unknown) => setActionError(e instanceof Error ? e.message : String(e)))}>
                      Use {f.module}
                    </Button>
                  ))}
                </>
              ) : undefined
            }
          >
            Runs that need it fail until this is fixed.
          </Notice>
        </div>
      ))}
      {actionError && (
        <div className="pv__pad">
          <Notice kind="error" title="That did not work." action={<Button onClick={() => setActionError(null)}>Dismiss</Button>}>
            {actionError}
          </Notice>
        </div>
      )}
      {menu && <ContextMenu at={menu.at} items={menuItems(menu.target)} onClose={() => setMenu(null)} />}
      {ask && <AskDialog ask={ask} onClose={() => setAsk(null)} onError={setActionError} />}
    </div>
  );
}
