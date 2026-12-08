// The flow graph: one node per step in flow order (state colour and icon, runtime, one or two key
// metrics, optional steps marked), edges in step order, and a context menu per step: Run to here,
// Rerun from here, Skip. Drawn with React Flow; the layout is a snake so 80 steps stay compact.

import { Controls, Handle, MarkerType, MiniMap, Position, ReactFlow } from "@xyflow/react";
import type { Edge, Node, NodeProps } from "@xyflow/react";
import { useEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent } from "react";

import "@xyflow/react/dist/style.css";

import { Button, icons } from "../../ui/index.ts";
import { runFlow, selectStep, toggleSkip, useFlow } from "./api.ts";
import { stepActions } from "./actions.ts";
import { StateIcon } from "./StateIcon.tsx";
import { NODE_H, NODE_W, STATE_LABEL, formatDuration, keyMetrics, layout } from "./model.ts";
import type { StepNode } from "./model.ts";
import type { StepInfo } from "./types.ts";

interface StepData extends Record<string, unknown> {
  step: StepInfo;
  node: StepNode;
  skipped: boolean;
  selected: boolean;
  menu: (id: string, x: number, y: number) => void;
}

type FlowNode = Node<StepData, "step">;

const SIDES = { left: Position.Left, right: Position.Right, top: Position.Top, bottom: Position.Bottom } as const;

function StepBox({ data }: NodeProps<FlowNode>) {
  const { step, node, skipped, selected } = data;
  const state = skipped && node.state === "pending" ? "skipped" : node.state;
  const metrics = keyMetrics(node.metrics);
  const cls = ["flow-node", `flow-node--${state}`, step.optional ? "flow-node--optional" : "", selected ? "flow-node--selected" : ""].join(" ");
  return (
    <div className={cls} data-testid={`step-${step.id}`} data-state={state} title={step.description || undefined}>
      {(["left", "right", "top"] as const).map((s) => (
        <Handle key={`t-${s}`} id={`t-${s}`} type="target" position={SIDES[s]} className="flow-handle" isConnectable={false} />
      ))}
      {(["left", "right", "bottom"] as const).map((s) => (
        <Handle key={`s-${s}`} id={`s-${s}`} type="source" position={SIDES[s]} className="flow-handle" isConnectable={false} />
      ))}
      <div className="flow-node__head">
        <span className="flow-node__icon">
          <StateIcon state={state} />
        </span>
        <span className="flow-node__name">{step.name}</span>
        <Button
          variant="icon"
          className="flow-node__more nodrag nopan"
          label={`Actions for ${step.name}`}
          title="Run to here, rerun from here, skip"
          onClick={(e) => {
            e.stopPropagation();
            const r = e.currentTarget.getBoundingClientRect();
            data.menu(step.id, r.left, r.bottom);
          }}
        >
          <icons.Ellipsis size={14} aria-hidden="true" />
        </Button>
      </div>
      <div className="flow-node__meta">
        <span className="flow-node__state">{STATE_LABEL[state]}</span>
        {node.durationMs !== null && <span>{formatDuration(node.durationMs)}</span>}
        {step.optional && <span className="flow-tag">{skipped ? "skipped by you" : "optional"}</span>}
      </div>
      {metrics.map((m) => (
        <div key={m} className="flow-node__metric">
          {m}
        </div>
      ))}
    </div>
  );
}

const nodeTypes = { step: StepBox };

/** Minimap squares carry the state as a tone; the node cards carry it as icon and word. */
const MINIMAP_TONE: Record<string, string> = { ok: "var(--state-ok)", warn: "var(--state-warn)", fail: "var(--state-error)", running: "var(--state-info)" };
const minimapColor = (n: Node) => MINIMAP_TONE[(n.data as StepData).node.state] ?? "var(--line-strong)";

interface MenuState {
  id: string;
  x: number;
  y: number;
}

function StepMenu({ menu, onClose }: { menu: MenuState; onClose: () => void }) {
  const steps = useFlow((s) => s.model.steps);
  const skip = useFlow((s) => s.skip);
  const running = useFlow((s) => s.run !== null);
  const hasHistory = useFlow((s) => s.history.length > 0);
  const step = steps.find((s) => s.id === menu.id);
  const list = useRef<HTMLDivElement>(null);

  // Keyboard: focus lands on the first enabled entry; arrows, Home and End move (like the kit Menu).
  useEffect(() => {
    const opener = document.activeElement as HTMLElement | null;
    list.current?.querySelector<HTMLElement>("[role=menuitem]:not(:disabled)")?.focus();
    // Escape or a pick leaves focus on <body>: give it back to the "Actions" button. A click elsewhere has moved it already.
    return () => void (document.activeElement === document.body && opener?.focus());
  }, [menu.id]);
  const onKeyDown = (e: KeyboardEvent) => {
    const items = [...(list.current?.querySelectorAll<HTMLElement>("[role=menuitem]:not(:disabled)") ?? [])];
    const at = items.indexOf(document.activeElement as HTMLElement);
    const target = { ArrowDown: items[(at + 1) % items.length], ArrowUp: items[(at - 1 + items.length) % items.length], Home: items[0], End: items[items.length - 1] }[e.key];
    if (target) {
      e.preventDefault();
      target.focus();
    }
  };

  useEffect(() => {
    const close = (e: Event) => {
      if (e instanceof KeyboardEvent && e.key !== "Escape") return;
      onClose();
    };
    window.addEventListener("keydown", close);
    window.addEventListener("pointerdown", close);
    return () => {
      window.removeEventListener("keydown", close);
      window.removeEventListener("pointerdown", close);
    };
  }, [onClose]);

  if (!step) return null;
  const rules = stepActions(step, steps, { running, hasHistory });
  const act = (f: () => void) => () => {
    onClose();
    f();
  };
  const skipped = skip.includes(step.id);
  return (
    <div ref={list} className="ui-menu__list flow-menu" role="menu" aria-label={`Actions for ${step.name}`} style={{ left: menu.x, top: menu.y }} onPointerDown={(e) => e.stopPropagation()} onKeyDown={onKeyDown}>
      <button type="button" role="menuitem" className="ui-menu__item" disabled={rules.runTo.disabled} onClick={act(() => void runFlow({ to: step.id }))}>
        Run to here
      </button>
      <button
        type="button"
        role="menuitem"
        className="ui-menu__item"
        disabled={rules.rerunFrom.disabled}
        title={rules.rerunFrom.reason}
        onClick={act(() => void runFlow({ from: step.id }))}
      >
        Rerun from here
      </button>
      <button
        type="button"
        role="menuitem"
        className="ui-menu__item"
        disabled={rules.skip.disabled}
        title={rules.skip.reason}
        onClick={act(() => toggleSkip(step.id))}
      >
        {skipped ? "Include this step again" : "Skip this step"}
      </button>
      <button type="button" role="menuitem" className="ui-menu__item" onClick={act(() => selectStep(step.id))}>
        Show details
      </button>
    </div>
  );
}

export function GraphView() {
  const steps = useFlow((s) => s.model.steps);
  const nodes = useFlow((s) => s.model.nodes);
  const skip = useFlow((s) => s.skip);
  const selected = useFlow((s) => s.selected);
  const [menu, setMenu] = useState<MenuState | null>(null);

  const placed = useMemo(() => layout(steps), [steps]);

  const rfNodes = useMemo<FlowNode[]>(
    () =>
      steps.map((step, i) => ({
        id: step.id,
        type: "step",
        position: { x: placed[i]!.x, y: placed[i]!.y },
        width: NODE_W,
        height: NODE_H,
        draggable: false,
        selectable: false,
        data: {
          step,
          node: nodes[step.id]!,
          skipped: skip.includes(step.id),
          selected: selected === step.id,
          menu: (id, x, y) => setMenu({ id, x, y }),
        },
      })),
    [steps, placed, nodes, skip, selected],
  );

  const edges = useMemo<Edge[]>(
    () =>
      steps.slice(1).map((step, i) => {
        const from = placed[i]!;
        const to = placed[i + 1]!;
        const active = nodes[step.id]?.state === "running";
        return {
          id: `${steps[i]!.id}->${step.id}`,
          source: steps[i]!.id,
          target: step.id,
          sourceHandle: `s-${from.to}`,
          targetHandle: `t-${to.from}`,
          type: "smoothstep",
          animated: active,
          markerEnd: { type: MarkerType.ArrowClosed },
          className: "flow-edge",
        };
      }),
    [steps, placed, nodes],
  );

  return (
    <div className="flow-graph" data-testid="flow-graph">
      <ReactFlow
        nodes={rfNodes}
        edges={edges}
        nodeTypes={nodeTypes}
        fitView
        // A two-finger swipe or a mouse wheel pans; a pinch (ctrl+wheel) zooms, as in the schematic.
        panOnScroll
        zoomOnScroll={false}
        minZoom={0.2}
        maxZoom={1.5}
        nodesConnectable={false}
        nodesDraggable={false}
        elementsSelectable={false}
        proOptions={{ hideAttribution: true }}
        onNodeClick={(_, n) => selectStep(n.id)}
        onNodeContextMenu={(e, n) => {
          e.preventDefault();
          setMenu({ id: n.id, x: e.clientX, y: e.clientY });
        }}
        onPaneClick={() => setMenu(null)}
      >
        <Controls showInteractive={false} position="bottom-left" />
        <MiniMap pannable zoomable style={{ width: 150, height: 96 }} ariaLabel="Overview of the flow" nodeColor={minimapColor} maskColor="var(--surface-0)" />
      </ReactFlow>
      {menu && <StepMenu menu={menu} onClose={() => setMenu(null)} />}
    </div>
  );
}
