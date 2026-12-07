import { useEffect, useState } from "react";

import { setStage } from "../../core/layout.ts";
import { useStore } from "../../core/store.ts";
import { api } from "../../ipc/index.ts";
import type { TemplateInfo, TreeNode } from "../../ipc/index.ts";
import { Button, Dialog } from "../../ui/index.ts";
import { Notice } from "../panel/Notice.tsx";
import { openFile } from "../editor/api.ts";
import "./project.css";
import { closeNewProject, createProject, newProjectStore, projectStore } from "./api.ts";

const sourceFiles = (nodes: TreeNode[]): TreeNode[] => nodes.flatMap((n) => (n.kind === "dir" ? sourceFiles(n.children ?? []) : /\.(s?v|vhd)$/i.test(n.name) ? [n] : []));

/** After New Project: the top module's file in the editor and the Design stage in front (Home stays open behind). */
export async function showTopModule(): Promise<void> {
  const { info, tree } = projectStore.get();
  const files = sourceFiles(tree);
  const file = files.find((f) => f.name.replace(/\.[^.]+$/, "") === info?.top) ?? files[0];
  setStage("design");
  if (file) await openFile(file.path);
}

/** The one New Project form. It is shown by `NewProjectDialog` for the command, the File menu, the Explorer and the Home tile. */
export function NewProjectForm({ onDone }: { onDone: () => void }) {
  const [templates, setTemplates] = useState<TemplateInfo[]>([]);
  const [name, setName] = useState("");
  const [template, setTemplate] = useState("blank_verilog");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    api
      .listTemplates()
      .then((t) => {
        if (!live) return;
        setTemplates(t);
        setTemplate((cur) => (t.some((x) => x.name === cur) ? cur : (t[0]?.name ?? cur)));
      })
      .catch((e: unknown) => live && setError(e instanceof Error ? e.message : String(e)));
    return () => {
      live = false;
    };
  }, []);

  const submit = async () => {
    if (busy || !name.trim()) return;
    setBusy(true);
    setError(null);
    try {
      // The project folder itself is created inside the chosen folder.
      const parent = await api.pickDirectory(`Choose where to create the ${name.trim()} folder (pick an existing folder)`);
      if (!parent) return;
      const ok = await createProject(parent, name.trim(), template);
      if (ok) {
        onDone();
        await showTopModule();
      }
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <form
        className="pt-form pf"
        id="new-project-form"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        <label>
          Project name
          <input value={name} onChange={(e) => setName(e.target.value)} placeholder="full_adder" spellCheck={false} />
        </label>
        <label>
          Template
          <select value={template} onChange={(e) => setTemplate(e.target.value)}>
            {templates.map((t) => (
              <option key={t.name} value={t.name}>
                {t.name}: {t.description}
              </option>
            ))}
          </select>
        </label>
        {error && (
          <Notice kind="error" title="The new project could not be set up." next="Check the name and pick a folder, then try again.">
            {error}
          </Notice>
        )}
      </form>
      <div className="ui-dialog__footer">
        <Button variant="primary" disabled={busy || !name.trim()} onClick={() => void submit()}>
          Choose folder and create
        </Button>
        <Button onClick={onDone}>Cancel</Button>
      </div>
    </>
  );
}

export function NewProjectDialog() {
  const open = useStore(newProjectStore);
  return (
    <Dialog open={open} title="New project" onClose={closeNewProject}>
      <NewProjectForm onDone={closeNewProject} />
    </Dialog>
  );
}
