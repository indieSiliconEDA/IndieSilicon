// The cards of the Home page. They take plain data and callbacks, so each one is tested with a fixture.
// Rule 5: nothing here says a design is ready for production; the Learning note comes from the core.

import { useState } from "react";
import type { ReactNode } from "react";

import type { ProjectStatus, ProjectSummary, RecentProject, StageState } from "../../ipc/index.ts";
import { Button, Card, EmptyState, KeyValueList, Logo, StatusPill, Table, icons } from "../../ui/index.ts";
import type { Column, Status } from "../../ui/index.ts";
import { DASH, when } from "./format.ts";

const orDash = (v: string | number | null | undefined): string => (v === null || v === undefined ? DASH : String(v));
const fixed = (v: number | null | undefined, digits: number, unit: string): string => (v === null || v === undefined ? DASH : `${Number(v.toFixed(digits))} ${unit}`);

export function LearningBanner({ note }: { note: string | null }) {
  return (
    <div className="home-learning" role="note">
      <StatusPill status="learning">Learning PDK</StatusPill>
      {note && <span>{note}</span>}
    </div>
  );
}

export function Welcome({ project }: { project: string | null }) {
  return (
    <header className="home-welcome">
      <h1>
        <Logo size={36} />
        Welcome to IndieSilicon Studio
      </h1>
      <p>{project ? `Project ${project} is open.` : "Open a project or start a new one."}</p>
    </header>
  );
}

function Tile({ icon, title, hint, reason, onClick }: { icon: ReactNode; title: string; hint: string; reason?: string | null; onClick: () => void }) {
  const reasonId = `tile-reason-${title.replace(/\W+/g, "-")}`;
  return (
    <li>
      <Button className="home-tile" disabled={!!reason} aria-describedby={reason ? reasonId : undefined} onClick={onClick}>
        <span className="home-tile__icon" aria-hidden="true">
          {icon}
        </span>
        <span className="home-tile__title">{title}</span>
        <span className="home-tile__hint" id={reason ? reasonId : undefined}>
          {reason ?? hint}
        </span>
      </Button>
    </li>
  );
}

export interface QuickStartProps {
  /** Why Run Simulation is unavailable, or null. */
  simReason: string | null;
  synthReason: string | null;
  onNew: () => void;
  onOpen: () => void;
  /** Opens the "project in the engine" dialog. Set only when the machine has an engine to browse. */
  onEngine?: () => void;
  onSim: () => void;
  onSynth: () => void;
}

export function QuickStart(p: QuickStartProps) {
  return (
    <Card title="Quick start">
      <ul className="home-tiles">
        <Tile icon={<icons.Plus size={20} />} title="New Project" hint="Start from a template" onClick={p.onNew} />
        <Tile icon={<icons.FolderOpen size={20} />} title="Open Project" hint="Pick a folder with indie.toml" onClick={p.onOpen} />
        {p.onEngine && <Tile icon={<icons.HardDrive size={20} />} title="Engine files" hint="Open a project stored in the engine" onClick={p.onEngine} />}
        <Tile icon={<icons.Play size={20} />} title="Run Simulation" hint="Compile and run the testbench" reason={p.simReason} onClick={p.onSim} />
        <Tile icon={<icons.Cpu size={20} />} title="Run Synthesis" hint="Generic Yosys synthesis" reason={p.synthReason} onClick={p.onSynth} />
      </ul>
    </Card>
  );
}

function lastRunPill(s: ProjectSummary | null): { status: Status; text: string } {
  if (!s) return { status: "warn", text: "Unreadable" };
  if (!s.last_run) return { status: "neutral", text: "Not run" };
  return s.last_run.ok ? { status: "ok", text: "Passed" } : { status: "error", text: "Failed" };
}

export function RecentTable({ rows, onOpen, onRemove }: { rows: RecentProject[]; onOpen: (path: string) => void; onRemove: (path: string) => void }) {
  const columns: Column<RecentProject>[] = [
    { header: "Project", width: "minmax(0,1.2fr)", cell: (r) => (
        <span title={r.engine ? `${r.engine.distro}:${r.engine.path}` : r.path}>
          {r.name}
          {r.engine && <span className="home-where"> engine: {r.engine.path}</span>}
        </span>
      ),
    },
    { header: "Last modified", width: "minmax(0,140px)", cell: (r) => when(r.summary?.modified) },
    {
      header: "Target PDK",
      width: "minmax(0,1fr)",
      cell: (r) => (
        <span className="home-pdk">
          {orDash(r.summary?.pdk)}
          {r.summary?.pdk_class === "learning" && <StatusPill status="learning">Learning</StatusPill>}
        </span>
      ),
    },
    { header: "Last run", width: "minmax(0,1.2fr)", cell: (r) => (r.summary?.last_run ? `${r.summary.last_run.op}, ${when(r.summary.last_run.finished_at)}` : DASH) },
    {
      header: "Status",
      width: "minmax(0,130px)",
      cell: (r) => {
        const p = lastRunPill(r.summary);
        return <StatusPill status={p.status}>{p.text}</StatusPill>;
      },
    },
    {
      header: "Actions",
      width: "44px",
      cell: (r) => (
        // The row opens the project on click and on Enter; this button must not.
        <span onClick={(e) => e.stopPropagation()} onKeyDown={(e) => e.stopPropagation()}>
          <Button variant="icon" label={`Remove ${r.name} from the list`} onClick={() => onRemove(r.path)}>
            <icons.X size={14} aria-hidden="true" />
          </Button>
        </span>
      ),
    },
  ];
  return (
    <Card title="Recent designs">
      {rows.length === 0 ? (
        <EmptyState icon={<icons.FolderOpen size={24} />} title="No recent designs" hint="Projects you open or create appear here." />
      ) : (
        <Table label="Recent designs" rows={rows} columns={columns} height={320} rowHeight={32} onSelect={(i) => rows[i] && onOpen(rows[i].path)} />
      )}
    </Card>
  );
}

export function CurrentProjectCard({ summary, onShare }: { summary: ProjectSummary | null; onShare?: () => Promise<void> }) {
  const clock = summary?.constraints ? `${summary.constraints.clock_port} at ${summary.constraints.clock_period_ns} ns` : DASH;
  const [shareError, setShareError] = useState<string | null>(null);
  const share = onShare && summary && (
    <Button title="Opens a prefilled post on GitHub Discussions in your browser; nothing is sent until you post it" onClick={() => onShare().then(() => setShareError(null), (e: Error) => setShareError(e.message))}>
      Share to community
    </Button>
  );
  return (
    <Card title="Current project" actions={share}>
      <KeyValueList
        items={[
          { label: "Name", value: orDash(summary?.name) },
          { label: "Target process", value: orDash(summary?.pdk) },
          { label: "Top module", value: orDash(summary?.top) },
          { label: "Language", value: orDash(summary?.language) },
          { label: "Constraints", value: clock },
        ]}
      />
      {shareError && <p role="alert">Could not open the browser: {shareError}</p>}
    </Card>
  );
}

export function LastRunCard({ summary }: { summary: ProjectSummary | null }) {
  const run = summary?.last_run ?? null;
  return (
    <Card title="Last run">
      <KeyValueList
        items={[
          {
            label: "Last run",
            value: run ? (
              <>
                {run.op} <StatusPill status={run.ok ? "ok" : "error"}>{run.ok ? "Passed" : "Failed"}</StatusPill>
              </>
            ) : (
              DASH
            ),
          },
          { label: "Finished", value: when(run?.finished_at) },
          { label: "Summary", value: run?.summary || DASH },
          { label: "Cells", value: orDash(summary?.synth?.cells) },
          { label: "Area", value: fixed(summary?.synth?.area_um2, 2, "um²") },
          { label: "WNS", value: fixed(summary?.sta?.wns_ns, 3, "ns") },
          { label: "Fmax", value: fixed(summary?.sta?.fmax_mhz, 1, "MHz") },
        ]}
      />
    </Card>
  );
}

const STATE: Record<StageState, { status: Status; text: string }> = {
  not_run: { status: "neutral", text: "Not run" },
  ok: { status: "ok", text: "Passing" },
  warn: { status: "warn", text: "Warnings" },
  fail: { status: "error", text: "Failing" },
};

/** The five items of the checklist and where each reads its state in the core's status. */
function healthItems(status: ProjectStatus): { label: string; state: StageState }[] {
  const stage = (id: string) => status.stages.find((s) => s.stage === id);
  const check = (id: string, key: string) => stage(id)?.checks.find((c) => c.id === key)?.state ?? "not_run";
  return [
    { label: "Lint", state: check("verify", "lint") },
    { label: "Sim", state: check("verify", "sim") },
    { label: "Synth", state: check("synthesize", "synth") },
    { label: "Implement", state: stage("implement")?.state ?? "not_run" },
    { label: "Analyze", state: stage("analyze")?.state ?? "not_run" },
  ];
}

/** A checklist and a count, never a percentage. */
export function HealthCard({ status }: { status: ProjectStatus }) {
  const items = healthItems(status);
  const passing = items.filter((i) => i.state === "ok").length;
  return (
    <Card title="Design health">
      <p className="home-health__count">
        {passing} of {items.length} stages passing
      </p>
      <ul className="home-health">
        {items.map((i) => (
          <li key={i.label}>
            <span>{i.label}</span>
            <StatusPill status={STATE[i.state].status}>{STATE[i.state].text}</StatusPill>
          </li>
        ))}
      </ul>
    </Card>
  );
}
