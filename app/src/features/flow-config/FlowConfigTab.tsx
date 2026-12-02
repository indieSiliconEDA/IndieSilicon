// The Flow config tab: variables grouped by stage with type-aware inputs, or the whole indie.toml
// in the Raw tab. Nothing is written until Save.

import { useEffect, useMemo, useState } from "react";

import { runCommand } from "../../core/registry.ts";
import { Button, EmptyState, StatusPill, icons } from "../../ui/index.ts";
import { useProjectRoot } from "../project/api.ts";
import {
  deepEqual,
  discard,
  isDirty,
  loadConfig,
  rerunFromChange,
  resetValue,
  saveConfig,
  saveRaw,
  setFilter,
  setRaw,
  setValue,
  showTab,
  useConfig,
} from "./api.ts";
import { FieldInput } from "./FieldInput.tsx";
import type { ConfigInfo, Issue, VarSpec } from "./types.ts";

import "../viewer-chrome.css";
import "./flow-config.css";

const STAGE_ORDER = ["General", "Synthesis", "Floorplan", "PDN", "Placement", "CTS", "Routing", "Signoff"];

const stepName = (id: string) => id.slice(id.lastIndexOf(".") + 1);

export function FlowConfigTab() {
  const root = useProjectRoot();
  const s = useConfig((c) => c);
  useEffect(() => {
    void loadConfig();
  }, [root]);

  if (!root) {
    return (
      <div className="vw ui-scope">
        <div className="vw-state">
          <EmptyState
            icon={<icons.Settings size={32} />}
            title="No project is open"
            hint="Open a project to edit its flow settings in indie.toml."
            action={
              <Button variant="primary" onClick={() => void runCommand("project.open")}>
                <icons.FolderOpen size={14} aria-hidden="true" />
                Open project
              </Button>
            }
          />
        </div>
      </div>
    );
  }
  const dirty = isDirty(s);
  const errors = (s.tab === "raw" ? s.rawIssues : (s.preview?.issues ?? [])).filter((i) => i.level === "error");
  const canSave = dirty && !s.busy && (s.tab === "raw" ? s.raw !== null && !s.rawError && errors.length === 0 : errors.length === 0);
  const inv = s.tab === "form" ? s.preview?.invalidation : null;
  const loading = !s.info && !s.error;

  return (
    <div className="fc-tab vw ui-scope">
      <div className="vw-bar" role="toolbar" aria-label="Flow config">
        <div role="tablist" aria-label="View" className="ui-tabs__list fc-tabs">
          {(["form", "raw"] as const).map((t) => (
            <button key={t} type="button" role="tab" aria-selected={s.tab === t} className="ui-tabs__tab" onClick={() => showTab(t)} disabled={!s.info}>
              {t === "form" ? "Form" : "Raw"}
            </button>
          ))}
        </div>
        {s.tab === "form" && <input type="search" className="vw-input fc-filter" aria-label="Filter variables" placeholder="Filter variables" value={s.filter} onChange={(e) => setFilter(e.target.value)} />}
        <span className="vw-spacer" />
        <span aria-live="polite">
          {s.busy ? <StatusPill status="info">Working...</StatusPill> : dirty ? <StatusPill status="warn">Unsaved changes</StatusPill> : null}
        </span>
        <Button disabled={!dirty || s.busy} onClick={discard}>
          Discard
        </Button>
        <Button variant="primary" disabled={!canSave} onClick={() => void (s.tab === "raw" ? saveRaw() : saveConfig())}>
          <icons.Save size={14} aria-hidden="true" />
          Save
        </Button>
      </div>

      {s.info && !s.info.verified && (
        <div className="vw-notice vw-notice--warn" role="note">
          <icons.TriangleAlert size={14} aria-hidden="true" />
          {s.info.note ?? "These variables were not verified against a run."}
        </div>
      )}
      {s.error && (
        <div className="vw-notice vw-notice--error fc-alert" role="alert">
          <icons.CircleAlert size={14} aria-hidden="true" />
          <span>{s.error}</span>
          {!s.info && (
            <>
              <span className="vw-spacer" />
              <Button onClick={() => void loadConfig()}>
                <icons.RefreshCw size={14} aria-hidden="true" />
                Try again
              </Button>
            </>
          )}
        </div>
      )}
      <div className="fc-hint" aria-live="polite">
        {inv && (
          <>
            <icons.Info size={14} aria-hidden="true" />
            <span>
              Saving this reruns the flow from <strong>{stepName(inv.from)}</strong> ({inv.rerun} of {inv.total} steps, set by <code>{inv.caused_by}</code>). Earlier steps keep their results.
            </span>
          </>
        )}
        {!dirty && s.saved_change && (
          <>
            <icons.CircleCheck size={14} aria-hidden="true" />
            <span>
              Saved. Rerun from <strong>{stepName(s.saved_change.from)}</strong> ({s.saved_change.rerun} of {s.saved_change.total} steps)
            </span>
            <Button onClick={() => void rerunFromChange()}>Rerun from {stepName(s.saved_change.from)}</Button>
          </>
        )}
      </div>

      {s.tab === "form" ? (
        s.info ? (
          <Form info={s.info} issues={s.preview?.issues ?? []} />
        ) : (
          loading && (
            <div className="vw-state" role="status">
              <EmptyState icon={<icons.LoaderCircle size={32} className="vw-spin" />} title="Reading the flow settings" hint="Looking at indie.toml and the flow's variables." />
            </div>
          )
        )
      ) : (
        <RawEditor />
      )}
    </div>
  );
}

function RawEditor() {
  const raw = useConfig((c) => c.raw);
  const err = useConfig((c) => c.rawError);
  const issues = useConfig((c) => c.rawIssues);
  return (
    <div className="fc-raw">
      <textarea className="vw-input fc-textarea" aria-label="indie.toml" spellCheck={false} value={raw ?? ""} onChange={(e) => setRaw(e.target.value)} />
      {err ? (
        <pre className="fc-alert fc-alert--raw" role="alert">
          {err}
        </pre>
      ) : (
        <ul className="fc-issues" aria-label="Problems">
          {issues.length === 0 && (
            <li className="fc-ok">
              <icons.CircleCheck size={14} aria-hidden="true" />
              TOML is valid.
            </li>
          )}
          {issues.map((i) => (
            <li key={i.name} data-level={i.level}>
              {i.level === "error" ? <icons.CircleX size={14} aria-hidden="true" /> : <icons.TriangleAlert size={14} aria-hidden="true" />}
              <span>
                <code>{i.name}</code>: {i.message}
              </span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function Form({ info, issues }: { info: ConfigInfo; issues: Issue[] }) {
  const values = useConfig((c) => c.values);
  const rawFilter = useConfig((c) => c.filter);
  const filter = rawFilter.trim().toLowerCase();
  const stages = useMemo(() => {
    const by = new Map<string, VarSpec[]>();
    for (const v of info.variables) {
      if (v.managed) continue;
      if (filter && !v.name.toLowerCase().includes(filter) && !v.description.toLowerCase().includes(filter)) continue;
      by.set(v.stage, [...(by.get(v.stage) ?? []), v]);
    }
    return STAGE_ORDER.filter((n) => by.has(n)).map((n) => ({ name: n, vars: by.get(n)! }));
  }, [info, filter]);
  const [closed, setClosed] = useState<Record<string, boolean>>({});

  if (stages.length === 0) {
    return (
      <div className="vw-state">
        <EmptyState
          icon={<icons.Search size={32} />}
          title="No variables match"
          hint="Nothing in the flow settings has that name or description."
          action={
            filter ? (
              <Button variant="primary" onClick={() => setFilter("")}>
                Clear the filter
              </Button>
            ) : undefined
          }
        />
      </div>
    );
  }
  return (
    <div className="fc-form">
      {stages.map(({ name, vars }) => {
        const setCount = vars.filter((v) => v.name in values).length;
        // Open by default; a filter always shows its matches.
        const open = !!filter || !closed[name];
        return (
          <section key={name} className="fc-stage" aria-label={name}>
            <button type="button" className="fc-stagehead" aria-expanded={open} onClick={() => setClosed((c) => ({ ...c, [name]: open }))}>
              {open ? <icons.ChevronDown size={14} aria-hidden="true" /> : <icons.ChevronRight size={14} aria-hidden="true" />}
              {name}
              <span className="fc-count">
                {setCount > 0 ? `${setCount} set, ` : ""}
                {vars.length} variables
              </span>
            </button>
            {open && vars.map((v) => <Field key={v.name} spec={v} value={values[v.name]} issues={issues.filter((i) => i.name === v.name)} />)}
          </section>
        );
      })}
    </div>
  );
}

function Field({ spec, value, issues }: { spec: VarSpec; value: unknown; issues: Issue[] }) {
  const [info, setInfo] = useState(false);
  const saved = useConfig((c) => c.saved);
  const isSet = value !== undefined;
  const changed = isSet && !deepEqual(value, spec.default);
  const unsaved = !deepEqual(value, saved[spec.name]);
  const id = `fc-${spec.name}`;
  const defaultText = spec.default === null ? "none" : typeof spec.default === "string" ? spec.default : JSON.stringify(spec.default);
  return (
    <div className="fc-field" data-changed={changed} data-unsaved={unsaved}>
      <div className="fc-row">
        <label htmlFor={id} className="fc-name" title={spec.description}>
          <code>{spec.name}</code>
          {spec.units && <span className="fc-units"> ({spec.units})</span>}
        </label>
        <FieldInput spec={spec} value={value} onChange={(v) => setValue(spec.name, v)} onReset={() => resetValue(spec.name)} id={id} describedBy={`${id}-d`} />
        <span className="fc-default">default: {defaultText}</span>
        {changed && (
          <span className="fc-badge" title="Different from the default">
            <icons.Pencil size={11} aria-hidden="true" />
            changed
          </span>
        )}
        {unsaved && (
          <span className="fc-badge fc-badge--unsaved" title="Not saved to indie.toml yet">
            unsaved
          </span>
        )}
        <span className="fc-tools">
          <Button variant="icon" label={`Reset ${spec.name} to its default`} disabled={!isSet} onClick={() => resetValue(spec.name)}>
            <icons.RotateCcw size={14} aria-hidden="true" />
          </Button>
          <Button variant="icon" label={`About ${spec.name}`} aria-expanded={info} onClick={() => setInfo(!info)}>
            <icons.CircleHelp size={14} aria-hidden="true" />
          </Button>
        </span>
      </div>
      {info && (
        <p id={`${id}-d`} className="fc-desc">
          {spec.description} <span className="fc-dim">Reruns from {stepName(spec.first_step)}.</span>
          {spec.deprecated_names.length > 0 && <span className="fc-dim"> Old name: {spec.deprecated_names.join(", ")}.</span>}
        </p>
      )}
      {issues.map((i) => (
        <p key={i.message} className="fc-issue" data-level={i.level} role={i.level === "error" ? "alert" : undefined}>
          {i.level === "error" ? <icons.CircleX size={14} aria-hidden="true" /> : <icons.TriangleAlert size={14} aria-hidden="true" />}
          {i.message}
        </p>
      ))}
    </div>
  );
}
