// The Synthesize browser: the last synthesis result (from the core's project summary and status, as
// shown) and the module hierarchy of the schematic data. Opening a module opens the schematic.

import { useEffect } from "react";

import { openTab } from "../../../core/tabs.ts";
import { Button, EmptyState, KeyValueList, StatusPill, icons } from "../../../ui/index.ts";
import type { Status } from "../../../ui/index.ts";
import { DASH } from "../../home/format.ts";
import { refreshSummary, useSummary } from "../../home/api.ts";
import { SCHEMATIC_TAB_ID, SCHEMATIC_TAB_KIND, currentModuleName, generateSchematic, openSchematic, resetSchematic, schematicStore, showModule, useSchematic } from "../../schematic/api.ts";
import { displayModuleName, hierarchy } from "../../schematic/model.ts";
import type { HierNode } from "../../schematic/model.ts";
import { inTauri } from "../../../ipc/index.ts";
import { useProjectRoot } from "../../project/api.ts";
import { useProjectStatus } from "../../stages/api.ts";
import type { StageState } from "../../stages/types.ts";
import "./workspace.css";

const STATE: Record<StageState, { status: Status; text: string }> = {
  not_run: { status: "neutral", text: "Not run" },
  ok: { status: "ok", text: "Passing" },
  warn: { status: "warn", text: "Warnings" },
  fail: { status: "error", text: "Failing" },
};

/** Shows `module` in the schematic tab without running anything (the data is already loaded). */
export function openModule(module: string): void {
  showModule(module);
  openTab({ id: SCHEMATIC_TAB_ID, kind: SCHEMATIC_TAB_KIND, title: "Schematic" });
}

function Row({ node, depth, current }: { node: HierNode; depth: number; current: string | null }) {
  const label = displayModuleName(node.module);
  const selected = node.module === current;
  return (
    <>
      <li className="ws-row" data-selected={selected} style={{ paddingLeft: depth * 12 }}>
        <button type="button" className="ws-row__main" aria-current={selected ? "true" : undefined} title={`Show the schematic of ${label}`} onClick={() => openModule(node.module)}>
          <span className="ws-row__name">
            {node.instance ? `${node.instance}: ` : ""}
            {label}
          </span>
          <span className="ws-row__meta">
            {node.cells} cell{node.cells === 1 ? "" : "s"}
            {node.cyclic ? ", recursive" : ""}
          </span>
        </button>
      </li>
      {node.children.map((c) => (
        <Row key={`${c.instance}:${c.module}`} node={c} depth={depth + 1} current={current} />
      ))}
    </>
  );
}

export function SynthesisBrowser() {
  const root = useProjectRoot();
  const data = useSchematic((s) => s.data);
  const running = useSchematic((s) => s.status === "running");
  const current = useSchematic(currentModuleName);
  const summary = useSummary();
  const stage = useProjectStatus().stages.find((s) => s.stage === "synthesize");

  useEffect(() => {
    if (root) void refreshSummary();
  }, [root]);

  // Build the module list on its own the first time the page shows (a failure stays shown, not retried).
  // Only in the app: a plain browser has no Yosys behind it.
  const idle = useSchematic((s) => s.status === "idle");
  useEffect(() => {
    if (!root || !inTauri()) return;
    if (schematicStore.get().root !== null && schematicStore.get().root !== root) resetSchematic();
    if (idle && schematicStore.get().data === null) void generateSchematic();
  }, [root, idle]);

  if (!root) return <EmptyState icon={<icons.Cpu size={24} />} title="No project open" hint="Open a project to synthesize it." />;

  const state = STATE[stage?.state ?? "not_run"];
  const top = data ? (data.index.top ?? data.index.modules[0]?.name ?? null) : null;
  const tree = data && top ? hierarchy(data.index, top) : null;
  const synth = summary?.synth ?? null;
  return (
    <div className="ws" role="group" aria-label="Synthesis">
      <div className="ws__head">
        <h2 className="ws__title">Synthesis</h2>
      </div>
      <section className="ws__section" aria-label="Last synthesis">
        <h3 className="ws__heading">Last synthesis</h3>
        <KeyValueList
          items={[
            { label: "State", value: <StatusPill status={state.status}>{state.text}</StatusPill> },
            { label: "Cells", value: synth?.cells ?? DASH },
            { label: "Area", value: synth?.area_um2 != null ? `${Number(synth.area_um2.toFixed(1))} um2` : DASH },
            { label: "Run", value: synth?.run ?? DASH },
          ]}
        />
        {stage?.summary && <p className="ws__note">{stage.summary}</p>}
      </section>
      <section className="ws__section" aria-label="Modules">
        <h3 className="ws__heading">Modules</h3>
        {tree ? (
          <ul className="ws-tree" aria-label="Module hierarchy">
            <Row node={tree} depth={0} current={current} />
          </ul>
        ) : (
          <EmptyState
            icon={<icons.Network size={24} />}
            title="No schematic yet"
            hint="Build it once to browse the modules."
            action={
              <Button variant="primary" disabled={running} onClick={() => void openSchematic()}>
                {running ? "Building..." : "Build schematic"}
              </Button>
            }
          />
        )}
      </section>
    </div>
  );
}
