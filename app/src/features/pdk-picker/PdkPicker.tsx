// The project's PDK as a dropdown on the Implement stage row. Choosing one writes `[pdk] name`
// in indie.toml through core (`indie pdk use`), then the flow steps are read again.

import { useEffect, useId, useState } from "react";

import { icons } from "../../ui/index.ts";
import { loadFlow, useFlow } from "../flow/api.ts";
import type { PdkInfo } from "../onboarding/model.ts";
import { useProjectRoot } from "../project/api.ts";
import { pdkBridge } from "./bridge.ts";
import "./pdk-picker.css";

const optionLabel = (p: PdkInfo): string =>
  `${p.name} · ${p.node}${p.class_label === "Fab" ? "" : ` · ${p.class_label}`}${p.installed === false ? " · not installed" : ""}`;

export function PdkPicker() {
  const root = useProjectRoot();
  const current = useFlow((s) => s.info?.pdk ?? null);
  const [list, setList] = useState<PdkInfo[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<{ kind: "error" | "info"; text: string } | null>(null);
  const id = useId();

  useEffect(() => {
    setList(null);
    setNote(null);
    if (!root) return;
    let stale = false;
    pdkBridge.list(root).then(
      (l) => !stale && setList(l),
      (e: unknown) => {
        if (stale) return;
        // Not stuck on "Loading...": the current PDK stays shown, with the reason next to it.
        setList([]);
        setNote({ kind: "error", text: `The PDK list could not be read: ${e instanceof Error ? e.message : String(e)}` });
      },
    );
    return () => {
      stale = true;
    };
  }, [root]);

  if (!root) return null;

  const choose = async (name: string) => {
    setBusy(true);
    setNote(null);
    try {
      const set = await pdkBridge.use(root, name);
      await loadFlow();
      const p = list?.find((x) => x.name === set);
      if (p?.installed === false) setNote({ kind: "info", text: `${set} is not installed yet: install it in Set up IndieSilicon (Ctrl+K).` });
    } catch (e) {
      setNote({ kind: "error", text: `The PDK was not changed: ${e instanceof Error ? e.message : String(e)}` });
    } finally {
      setBusy(false);
    }
  };

  const known = list ?? [];
  const missing = current !== null && !known.some((p) => p.name === current);
  return (
    <span className="pdkpick">
      <label htmlFor={id} className="pdkpick__label">
        PDK
      </label>
      <select id={id} className="pdkpick__select" value={current ?? ""} disabled={busy || list === null} title={list === null ? "Reading the PDKs..." : "The PDK this project's flow uses (indie.toml [pdk])"} onChange={(e) => void choose(e.target.value)}>
        {current === null && (
          <option value="" disabled>
            {list === null ? "Loading..." : "Choose a PDK"}
          </option>
        )}
        {missing && <option value={current}>{current}</option>}
        {known.map((p) => (
          <option key={p.name} value={p.name}>
            {optionLabel(p)}
          </option>
        ))}
      </select>
      {/* An icon with the text as its tooltip: the stage row has no room for a sentence. */}
      {note && (
        <span className={`pdkpick__note pdkpick__note--${note.kind}`} role={note.kind === "error" ? "alert" : "status"} title={note.text}>
          {note.kind === "error" ? <icons.CircleAlert size={16} aria-hidden="true" /> : <icons.Info size={16} aria-hidden="true" />}
          <span className="sr-only">{note.text}</span>
        </span>
      )}
    </span>
  );
}
