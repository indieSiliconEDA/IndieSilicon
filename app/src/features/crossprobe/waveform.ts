// The cross-probe side of the waveform viewer:
//   editor -> waveform  "Add to waveform" asks the elaboration index which instance(s) an identifier
//                       means (replacing 3D's dut/uut guess), via `setSignalResolver`
//   waveform -> editor  Surfer's signal context menu: Go to declaration, Add drivers, Add loads
//                       (WCP events), answered from the index
//   panel -> waveform   "Add to waveform" buttons in the Trace panel

import { getProjectRoot } from "../project/api.ts";
import { setNotice, targetTabId, waitForView, waveformsStore } from "../waveform/api.ts";
import type { SignalResolver, WaveformView } from "../waveform/api.ts";
import { registerCapability } from "../waveform/wcp.ts";
import type { WcpEvent } from "../waveform/wcp.ts";
import { waveformBridge } from "../waveform/bridge.ts";
import type { WaveformControl } from "../waveform/control.ts";
import { alignToWave, leafOf } from "./align.ts";
import { crossprobeBridge } from "./bridge.ts";
import { ensureIndex } from "./session.ts";
import { gotoDeclaration, pickInstances, projectFile } from "./trace.ts";
import type { SignalHit } from "./types.ts";

/** What Surfer's WCP calls these (announced in the greeting so its context menu shows them). */
export const SURFER_EVENTS = ["goto_declaration", "add_drivers", "add_loads"] as const;

/** Index paths -> the waveform's own names, looked up in the signals of `view`'s file. */
async function waveNamesFor(view: WaveformView, paths: string[]): Promise<{ names: string[]; missing: string[] }> {
  const names: string[] = [];
  const missing: string[] = [];
  const seen = new Map<string, string[]>();
  for (const path of paths) {
    const leaf = leafOf(path);
    let candidates = seen.get(leaf);
    if (!candidates) {
      candidates = await waveformBridge.findSignals(view.file, leaf);
      seen.set(leaf, candidates);
    }
    const found = alignToWave(path, candidates);
    if (found.length === 0) missing.push(path);
    for (const f of found) if (!names.includes(f)) names.push(f);
  }
  return { names, missing };
}

export interface AddPathsResult {
  ok: boolean;
  message: string;
  added: string[];
}

/** Adds the signals at these index paths to a viewer (`view`, else the last one shown). */
export async function addPathsToWaveform(paths: string[], view?: WaveformView): Promise<AddPathsResult> {
  if (paths.length === 0) return { ok: false, message: "Nothing to add.", added: [] };
  let v = view;
  if (!v) {
    const tabId = targetTabId();
    if (!tabId) return { ok: false, message: "Open a waveform first (run Sim, then Open waveform).", added: [] };
    try {
      v = await waitForView(tabId);
    } catch (e) {
      return { ok: false, message: e instanceof Error ? e.message : String(e), added: [] };
    }
  }
  try {
    await v.loaded;
    const { names, missing } = await waveNamesFor(v, paths);
    if (names.length === 0) return { ok: false, message: `${paths.length === 1 ? paths[0] : "These signals"} is not in ${v.file.name}.`, added: [] };
    await v.control.addSignals(names);
    const note = missing.length > 0 ? `. Not in the waveform: ${missing.join(", ")}` : "";
    const message = `Added ${names.join(", ")}${note}`;
    setNotice(v.tabId, message);
    return { ok: true, message, added: names };
  } catch (e) {
    const message = e instanceof Error ? e.message : String(e);
    setNotice(v.tabId, message, true);
    return { ok: false, message, added: [] };
  }
}

// ---- editor -> waveform -------------------------------------------------------------------

const show = (hits: SignalHit[]) => hits.map((h) => h.path).join(", ");

/**
 * The resolver 3D's "Add to waveform" uses. Returns null (so 3D falls back to its guess) when no
 * index can be had or the identifier is not a signal of the elaborated design.
 */
export const resolveForWaveform: SignalResolver = async ({ name, waveNames, file, line }) => {
  const root = getProjectRoot();
  if (!root) return null;
  const state = await ensureIndex();
  if (!state.status?.available) return null;
  const rel = projectFile(file);
  const found = await crossprobeBridge.find({ root, name, ...(rel ? { file: rel } : {}), ...(line ? { line } : {}) });
  if (found.hits.length === 0) return null;

  const pairs = found.hits
    .map((hit) => ({ hit, wave: alignToWave(hit.path, waveNames) }))
    .filter((p) => p.wave.length > 0);
  if (pairs.length === 0) {
    return { names: [], message: `${name} is ${show(found.hits)} in the design, but that is not in this waveform (was it dumped?).` };
  }
  const only = pairs[0]!;
  if (pairs.length === 1) {
    const hint = found.hits.length > pairs.length ? ` (${found.hits.length - 1} other instance(s) are not in this waveform)` : "";
    return { names: only.wave, message: `${only.hit.path}${hint}` };
  }
  const chosen = await pickInstances("waveform", `"${name}" is in ${pairs.length} instances. Add which?`, pairs.map((p) => p.hit));
  if (!chosen || chosen.length === 0) return { names: [], message: "No instance chosen." };
  const names = chosen.flatMap((h) => pairs.find((p) => p.hit.path === h.path)?.wave ?? []);
  return { names, message: `Added ${chosen.length} of ${pairs.length} instances` };
};

// ---- waveform -> editor -------------------------------------------------------------------

const variableOf = (e: WcpEvent): string | null => (typeof e["variable"] === "string" ? e["variable"] : null);

/** Signals feeding (drivers) or fed by (loads) the signal at `path`, as index paths. */
async function relatedPaths(path: string, which: "drivers" | "loads"): Promise<{ paths: string[]; error?: string }> {
  const root = getProjectRoot();
  if (!root) return { paths: [], error: "Open a project first." };
  const state = await ensureIndex();
  if (!state.status?.available) return { paths: [], error: state.message ?? "The design has not been elaborated yet." };
  const hits = await crossprobeBridge.resolvePath({ root, path });
  if (hits.length === 0) return { paths: [], error: `${path} is not in the elaborated design.` };
  const out: string[] = [];
  for (const hit of hits.slice(0, 1)) {
    const c = await crossprobeBridge.connections({ root, path: hit.path });
    for (const l of c?.[which] ?? []) {
      for (const p of l.related) if (p !== hit.path && !out.includes(p)) out.push(p);
    }
  }
  return { paths: out };
}

async function handleEvent(view: WaveformView, e: WcpEvent): Promise<void> {
  const variable = variableOf(e);
  if (!variable) return;
  switch (e.event) {
    case "goto_declaration": {
      const r = await gotoDeclaration(variable);
      setNotice(view.tabId, r.message, !r.ok);
      return;
    }
    case "add_drivers":
    case "add_loads": {
      const which = e.event === "add_drivers" ? "drivers" : "loads";
      const r = await relatedPaths(variable, which);
      if (r.error) return setNotice(view.tabId, r.error, true);
      if (r.paths.length === 0) return setNotice(view.tabId, `${variable} has no ${which} inside the design (a port at the top, or a constant).`);
      await addPathsToWaveform(r.paths, view);
      return;
    }
    default:
      return;
  }
}

/** Announces the capabilities and listens on every viewer that opens. Returns the cleanup. */
export function installWaveformEvents(): () => void {
  for (const c of SURFER_EVENTS) registerCapability(c);
  const attached = new WeakMap<WaveformControl, () => void>();
  const sync = () => {
    for (const view of Object.values(waveformsStore.get().views)) {
      if (attached.has(view.control)) continue;
      attached.set(
        view.control,
        view.control.onEvent((e) => {
          if ((SURFER_EVENTS as readonly string[]).includes(e.event)) {
            handleEvent(view, e).catch((err: unknown) => setNotice(view.tabId, err instanceof Error ? err.message : String(err), true));
          }
        }),
      );
    }
  };
  sync();
  const off = waveformsStore.subscribe(sync);
  return () => {
    off();
    for (const view of Object.values(waveformsStore.get().views)) attached.get(view.control)?.();
  };
}
