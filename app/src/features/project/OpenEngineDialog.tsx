import { useState } from "react";

import { useStore } from "../../core/store.ts";
import { Button, Dialog } from "../../ui/index.ts";
import { Notice } from "../panel/Notice.tsx";
import "./project.css";
import { browseEngineFiles, closeEngineDialog, openEngineStore, openProjectDir, projectStore } from "./api.ts";

/** Open a project that is stored inside the engine (WSL): type its Linux path or its `\\wsl.localhost` path, or browse the engine's files. */
export function OpenEngineForm({ onDone }: { onDone: () => void }) {
  const [path, setPath] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const browse = async () => {
    setError(null);
    try {
      const picked = await browseEngineFiles();
      if (picked) setPath(picked);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  };

  const submit = async () => {
    const dir = path.trim();
    if (busy || !dir) return;
    setBusy(true);
    setError(null);
    try {
      if (await openProjectDir(dir)) onDone();
      else setError(projectStore.get().error ?? "The project could not be opened.");
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <form
        className="pt-form pf"
        id="open-engine-form"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        <p className="pt-hint">The files stay in the engine and every tool runs there. Nothing is copied to Windows.</p>
        <label>
          Project folder
          <input value={path} onChange={(e) => setPath(e.target.value)} placeholder="/home/you/my_chip" spellCheck={false} autoFocus />
        </label>
        {error && (
          <Notice kind="error" title="The project could not be opened." next="Check the folder holds an indie.toml.">
            {error}
          </Notice>
        )}
      </form>
      <div className="ui-dialog__footer">
        <Button variant="primary" disabled={busy || !path.trim()} onClick={() => void submit()}>
          Open
        </Button>
        <Button onClick={() => void browse()}>Browse engine files...</Button>
        <Button onClick={onDone}>Cancel</Button>
      </div>
    </>
  );
}

export function OpenEngineDialog() {
  const open = useStore(openEngineStore);
  return (
    <Dialog open={open} title="Open a project in the engine" onClose={closeEngineDialog}>
      <OpenEngineForm onDone={closeEngineDialog} />
    </Dialog>
  );
}
