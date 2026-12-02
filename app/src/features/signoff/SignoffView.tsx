import { useEffect, useState } from "react";

import { explainCheck, loadSignoff, setInputs, signoffStore, useSignoff } from "./api.ts";
import {
  activeCheck,
  antennaWorst,
  checkLabel,
  cornerRules,
  drcRules,
  fmt,
  fmtBox,
  fmtPower,
  irNets,
  lvsView,
  powerView,
  staPaths,
  staSummary,
  verdictOf,
} from "./model.ts";
import type { Group, Mode } from "./model.ts";
import { KIND_LABEL } from "./types.ts";
import type { Box, Check, CheckStatus, SignoffReport } from "./types.ts";
import { selectCheck, selectScope, shownGroup, useSelection, visibleGroups } from "./selection.ts";
import { Button, EmptyState, ProgressBar, StatusPill, icons } from "../../ui/index.ts";
import type { Status } from "../../ui/index.ts";
import { Notice } from "../panel/Notice.tsx";
import { VirtualTable } from "./VirtualTable.tsx";

/** Called by "Show in layout" with the DRC rule and the marker box (microns). Wired by task 8C. */
export type ShowInLayout = (rule: string, box: Box) => void;
/** Called by "Show path in layout" with the pins of the chosen timing path, in order (task 8C). */
export type ShowPathInLayout = (pins: string[]) => void;

const STATUS_TEXT: Record<CheckStatus, string> = { pass: "Pass", fail: "Fail", not_run: "Not run" };
const STATUS_PILL: Record<CheckStatus, Status> = { pass: "ok", fail: "error", not_run: "neutral" };

/** Icon shape plus the word; the colour only backs them up. */
function StatusBadge({ status }: { status: CheckStatus }) {
  return <StatusPill status={STATUS_PILL[status]}>{STATUS_TEXT[status]}</StatusPill>;
}

function Banner({ report }: { report: SignoffReport }) {
  const verdict = verdictOf(report);
  return (
    <section className={`sig-banner sig-banner--${verdict}`} aria-label="Readiness">
      {verdict === "learning" && (
        <>
          <h2>
            <icons.GraduationCap size={18} aria-hidden="true" />
            Predictive PDK, not manufacturable
          </h2>
          <p className="sig-dim">
            {report.pdk} is a {report.pdk_class} PDK. The checks below are for learning, whatever their result.
          </p>
        </>
      )}
      {verdict === "ready" && (
        <>
          <h2>
            <icons.CircleCheck size={18} aria-hidden="true" />
            Manufacturing-ready
          </h2>
          <p className="sig-dim">Every required check passed on {report.pdk}.</p>
        </>
      )}
      {verdict === "not_ready" && (
        <>
          <h2>
            <icons.CircleX size={18} aria-hidden="true" />
            Not ready
          </h2>
          <ul className="sig-blockers">
            {report.blockers.map((b, i) => (
              <li key={i}>{b}</li>
            ))}
          </ul>
        </>
      )}
      {/* Rule 5: the core's notes talk about submitting the design; a Learning PDK page never does. */}
      {verdict !== "learning" &&
        report.notes.map((n, i) => (
          <p key={i} className="sig-note">
            <icons.CircleAlert size={14} aria-hidden="true" />
            {n}
          </p>
        ))}
    </section>
  );
}

function Card({ group, selected, onSelect }: { group: Group; selected: boolean; onSelect: () => void }) {
  const n = group.checks.length;
  const passed = group.checks.filter((c) => c.status === "pass").length;
  return (
    <button type="button" className={`sig-card sig-card--${group.status}${selected ? " sig-card--selected" : ""}`} aria-pressed={selected} onClick={onSelect}>
      <span className="sig-card__title">{KIND_LABEL[group.kind]}</span>
      <StatusBadge status={group.status} />
      <span className="sig-card__summary">{n === 1 ? group.checks[0]!.summary : `${passed} of ${n} pass`}</span>
    </button>
  );
}

// ---- drill-downs ------------------------------------------------------------------------

function TimingDetail({ check, onShowPathInLayout }: { check: Check; onShowPathInLayout?: ShowPathInLayout }) {
  const [mode, setMode] = useState<Mode>("setup");
  const [picked, setPicked] = useState(0);
  const paths = staPaths(check, mode);
  const path = paths[Math.min(picked, paths.length - 1)];
  const s = staSummary(check, mode);
  return (
    <div>
      <div className="sig-row">
        <label>
          Check{" "}
          <select
            value={mode}
            onChange={(e) => {
              setMode(e.target.value as Mode);
              setPicked(0);
            }}
          >
            <option value="setup">Setup (max)</option>
            <option value="hold">Hold (min)</option>
          </select>
        </label>
        <span>
          Worst slack <b className={s.worst !== null && s.worst < 0 ? "sig-bad" : ""}>{fmt(s.worst, 4)} ns</b>
        </span>
        <span>TNS {fmt(s.tns, 4)} ns</span>
        <span>Violating endpoints {s.violations ?? "-"}</span>
      </div>
      <VirtualTable
        label="Worst paths"
        rows={paths}
        selected={path ? paths.indexOf(path) : undefined}
        onSelect={setPicked}
        height={140}
        columns={[
          { header: "Endpoint", width: "minmax(0,1.4fr)", cell: (p) => <span title={p.endpoint}>{p.endpoint}</span> },
          { header: "Startpoint", width: "minmax(0,1.4fr)", cell: (p) => <span title={p.startpoint}>{p.startpoint}</span> },
          { header: "Group", width: "minmax(0,0.7fr)", cell: (p) => p.group },
          { header: "Slack (ns)", width: "90px", align: "right", cell: (p) => <span className={p.met ? "" : "sig-bad"}>{fmt(p.slack_ns, 4)}</span> },
        ]}
      />
      {path && (
        <>
          <h4>
            Stages of the path to {path.endpoint} <span className="sig-dim">(slack {fmt(path.slack_ns, 4)} ns)</span>{" "}
            <Button
              disabled={!onShowPathInLayout}
              title={onShowPathInLayout ? "Highlight the cells of this path in the layout viewer" : "The layout viewer is not available"}
              onClick={() => onShowPathInLayout?.(path.stages.map((x) => x.pin))}
            >
              Show path in layout
            </Button>
          </h4>
          <VirtualTable
            label="Path stages"
            rows={path.stages}
            height={220}
            columns={[
              { header: "Pin / net", width: "minmax(0,2fr)", cell: (x) => <span title={x.pin}>{x.pin}</span> },
              { header: "Cell", width: "minmax(0,1.4fr)", cell: (x) => x.cell },
              { header: "Edge", width: "56px", cell: (x) => x.edge },
              { header: "Fanout", width: "60px", align: "right", cell: (x) => x.fanout ?? "" },
              { header: "Delay (ns)", width: "90px", align: "right", cell: (x) => fmt(x.delay_ns) },
              { header: "Arrival (ns)", width: "100px", align: "right", cell: (x) => fmt(x.arrival_ns) },
            ]}
          />
        </>
      )}
    </div>
  );
}

function DrcDetail({ check, onShowInLayout }: { check: Check; onShowInLayout?: ShowInLayout }) {
  const rules = drcRules(check);
  const [picked, setPicked] = useState(0);
  const rule = rules[Math.min(picked, rules.length - 1)];
  const locations: Box[] = rule?.locations ?? [];
  return (
    <div>
      <VirtualTable
        label="DRC rules"
        rows={rules}
        selected={rule ? rules.indexOf(rule) : undefined}
        onSelect={setPicked}
        height={180}
        columns={[
          { header: "Rule", width: "minmax(0,1.2fr)", cell: (r) => <span className="sig-mono">{r.rule}</span> },
          { header: "Count", width: "70px", align: "right", cell: (r) => r.count },
          { header: "Description", width: "minmax(0,2fr)", cell: (r) => <span title={r.description}>{r.description}</span> },
        ]}
      />
      {rule && (
        <>
          <h4>
            Locations of {rule.rule} <span className="sig-dim">({locations.length} of {rule.count} kept, microns)</span>
          </h4>
          <VirtualTable
            label="DRC locations"
            rows={locations}
            height={160}
            columns={[
              { header: "Marker box", width: "minmax(0,1fr)", cell: (b) => <span className="sig-mono">{fmtBox(b)}</span> },
              {
                header: "",
                width: "130px",
                cell: (b) => (
                  <Button
                    variant="ghost"
                    className="sig-row-btn"
                    disabled={!onShowInLayout}
                    title={onShowInLayout ? "Open this marker in the layout viewer" : "The layout viewer is not available yet"}
                    onClick={() => onShowInLayout?.(rule.rule, b)}
                  >
                    Show in layout
                  </Button>
                ),
              },
            ]}
          />
        </>
      )}
    </div>
  );
}

function LvsDetail({ check }: { check: Check }) {
  const v = lvsView(check);
  const pair = (p: { layout: number; schematic: number } | null) => (p ? `${p.layout} in layout, ${p.schematic} in schematic` : "-");
  return (
    <div>
      <p>
        Result: <b>{v.result || "-"}</b>. Devices: {pair(v.devices)}. Nets: {pair(v.nets)}.
      </p>
      <VirtualTable label="LVS mismatches" rows={v.mismatches} height={220} columns={[{ header: "Mismatch", width: "1fr", cell: (m) => <span className="sig-mono">{m}</span> }]} />
    </div>
  );
}

function AntennaDetail({ check }: { check: Check }) {
  const rows = antennaWorst(check);
  return (
    <VirtualTable
      label="Worst antenna violations"
      rows={rows}
      height={220}
      columns={[
        { header: "Net", width: "minmax(0,1.4fr)", cell: (a) => a.net },
        { header: "Pin", width: "minmax(0,1.4fr)", cell: (a) => a.pin },
        { header: "Layer", width: "80px", cell: (a) => a.layer },
        { header: "Ratio", width: "100px", align: "right", cell: (a) => `${fmt(a.partial_ratio, 1)} / ${fmt(a.required_ratio, 1)}` },
      ]}
    />
  );
}

function RulesDetail({ check }: { check: Check }) {
  return (
    <VirtualTable
      label="Violations per corner"
      rows={cornerRules(check)}
      height={220}
      columns={[
        { header: "Corner", width: "1fr", cell: (c) => c.corner },
        { header: "Max slew", width: "90px", align: "right", cell: (c) => c.slew },
        { header: "Max cap", width: "90px", align: "right", cell: (c) => c.cap },
        { header: "Max fanout", width: "100px", align: "right", cell: (c) => c.fanout },
      ]}
    />
  );
}

function IrDropDetail({ check }: { check: Check }) {
  const { limit, nets } = irNets(check);
  return (
    <div>
      {limit !== null && <p className="sig-dim">Limit: {limit} % of the supply.</p>}
      <VirtualTable
        label="IR drop per power net"
        rows={nets}
        height={160}
        columns={[
          { header: "Net", width: "1fr", cell: (n) => n.net },
          { header: "Corner", width: "1fr", cell: (n) => n.corner },
          { header: "Supply (V)", width: "100px", align: "right", cell: (n) => fmt(n.supply_v) },
          { header: "Worst drop (V)", width: "120px", align: "right", cell: (n) => fmt(n.worst_drop_v, 4) },
          { header: "Drop (%)", width: "90px", align: "right", cell: (n) => fmt(n.percent, 2) },
        ]}
      />
    </div>
  );
}

function PowerDetail({ check }: { check: Check }) {
  const p = powerView(check);
  return (
    <div>
      <p>
        Corner {p.corner || "-"}: total <b>{fmtPower(p.total_w)}</b> (internal {fmtPower(p.internal_w)}, switching {fmtPower(p.switching_w)}, leakage {fmtPower(p.leakage_w)}).
      </p>
      <div className="sig-split">
        <VirtualTable label="Power by group" rows={p.groups} height={160} columns={[{ header: "Group", width: "1fr", cell: (g) => g.name }, { header: "Total", width: "110px", align: "right", cell: (g) => fmtPower(g.total_w) }]} />
        <VirtualTable label="Power by corner" rows={p.corners} height={160} columns={[{ header: "Corner", width: "1fr", cell: (g) => g.name }, { header: "Total", width: "110px", align: "right", cell: (g) => fmtPower(g.total_w) }]} />
      </div>
    </div>
  );
}

function Detail({ group, onShowInLayout, onShowPathInLayout }: { group: Group; onShowInLayout?: ShowInLayout; onShowPathInLayout?: ShowPathInLayout }) {
  const scopes = useSelection().scopes;
  const check = activeCheck(group, scopes[group.kind]);
  const label = checkLabel(check, KIND_LABEL[check.kind]);
  const scopeName = group.kind === "sta" ? "Corner" : "Deck";
  return (
    <section className="sig-detail" aria-label={`${KIND_LABEL[group.kind]} details`}>
      <div className="sig-row sig-detail__head">
        <h3>{label}</h3>
        <StatusBadge status={check.status} />
        {group.checks.length > 1 && (
          <label>
            {scopeName}{" "}
            <select aria-label={scopeName} value={check.scope ?? ""} onChange={(e) => selectScope(group.kind, e.target.value)}>
              {group.checks.map((c) => (
                <option key={c.scope ?? ""} value={c.scope ?? ""}>
                  {c.scope} ({STATUS_TEXT[c.status]})
                </option>
              ))}
            </select>
          </label>
        )}
        <Button className="sig-explain" onClick={() => void explainCheck(check)} title="Ask the AI assistant about this check">
          <icons.Bot size={14} aria-hidden="true" />
          Explain
        </Button>
      </div>
      <p>{check.summary}</p>
      {/* Keyed by scope so a new corner or deck starts with its own selections. */}
      <div key={`${check.kind}:${check.scope ?? ""}`}>
        {check.status === "not_run" ? null : check.kind === "sta" ? (
          <TimingDetail check={check} onShowPathInLayout={onShowPathInLayout} />
        ) : check.kind === "drc" ? (
          <DrcDetail check={check} onShowInLayout={onShowInLayout} />
        ) : check.kind === "lvs" ? (
          <LvsDetail check={check} />
        ) : check.kind === "antenna" ? (
          <AntennaDetail check={check} />
        ) : check.kind === "max_slew_cap_fanout" ? (
          <RulesDetail check={check} />
        ) : check.kind === "ir_drop" ? (
          <IrDropDetail check={check} />
        ) : check.kind === "power" ? (
          <PowerDetail check={check} />
        ) : null}
      </div>
      {check.source_reports.length > 0 && (
        <details className="sig-dim">
          <summary>Reports</summary>
          <ul className="sig-mono">
            {check.source_reports.map((r) => (
              <li key={r}>{r}</li>
            ))}
          </ul>
        </details>
      )}
    </section>
  );
}

export function SignoffReportView({ report, onShowInLayout, onShowPathInLayout }: { report: SignoffReport; onShowInLayout?: ShowInLayout; onShowPathInLayout?: ShowPathInLayout }) {
  const groups = visibleGroups(report);
  // Starts on the first card that needs attention; the Analyze browser picks through the same store.
  const kind = useSelection().kind;
  const shown = shownGroup(groups, kind);
  return (
    <>
      <Banner report={report} />
      <div className="sig-cards" role="group" aria-label="Checks">
        {groups.map((g) => (
          <Card key={g.kind} group={g} selected={g === shown} onSelect={() => selectCheck(g.kind)} />
        ))}
      </div>
      {shown && <Detail key={shown.kind} group={shown} onShowInLayout={onShowInLayout} onShowPathInLayout={onShowPathInLayout} />}
    </>
  );
}

/** The signoff tab. The two layout callbacks are passed by the layout feature (task 8C). */
export function SignoffView({ onShowInLayout, onShowPathInLayout }: { onShowInLayout?: ShowInLayout; onShowPathInLayout?: ShowPathInLayout }) {
  const { report, loading, error, runDir, pdk } = useSignoff((s) => s);
  useEffect(() => {
    const s = signoffStore.get();
    if (!s.report && !s.loading) void loadSignoff();
  }, []);
  return (
    <div className="sig ui-scope pf">
      <form
        className="sig-form"
        onSubmit={(e) => {
          e.preventDefault();
          void loadSignoff();
        }}
      >
        <h2 className="sig-title">Signoff</h2>
        <label className="sig-form__field">
          Run directory
          <input value={runDir} placeholder="latest flow run" onChange={(e) => setInputs({ runDir: e.target.value })} />
        </label>
        <label className="sig-form__field">
          PDK
          <input value={pdk} placeholder="from indie.toml" onChange={(e) => setInputs({ pdk: e.target.value })} />
        </label>
        {/* A submit button, so Enter in a field reads the reports; the kit Button is always type=button. */}
        <button type="submit" className="ui-btn ui-btn--secondary" disabled={loading}>
          <icons.RefreshCw size={14} aria-hidden="true" />
          {loading ? "Reading..." : "Read reports"}
        </button>
      </form>
      {error && (
        <Notice kind="error" title="Could not read the signoff reports." next="Run the flow in the Implement stage, or type the run directory above, then read the reports again.">
          {error}
        </Notice>
      )}
      {loading && !report && <ProgressBar label="Reading the signoff reports" />}
      {report && (
        <>
          <p className="sig-dim sig-mono sig-run">{report.run_dir}</p>
          <SignoffReportView report={report} onShowInLayout={onShowInLayout} onShowPathInLayout={onShowPathInLayout} />
        </>
      )}
      {!report && !error && !loading && (
        <EmptyState
          icon={<icons.ShieldCheck size={28} aria-hidden="true" />}
          title="No signoff results yet"
          hint="Signoff reads the reports of a flow run. Run the flow in the Implement stage first, or point to a run directory above."
          action={<Button onClick={() => void loadSignoff()}>Read reports</Button>}
        />
      )}
    </div>
  );
}
