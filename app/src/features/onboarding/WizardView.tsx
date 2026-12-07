import { useEffect, useId, useState } from "react";

import { useStore } from "../../core/store.ts";
import { Button, Card, KeyValueList, Logo, ProgressBar, StatusPill, icons } from "../../ui/index.ts";
import { BackendList } from "../doctor/ToolTable.tsx";
import { Notice } from "../panel/Notice.tsx";
import { getSettings } from "../settings/api.ts";
import {
  cancelStep,
  checkUpdates,
  enableWsl,
  finishWizard,
  importEngine,
  installPdk,
  installTools,
  installUpdate,
  loadPdks,
  loadWizard,
  markStep,
  pickRootfs,
  loadDrives,
  setupEverything,
  pullEngine,
  refreshDetect,
  saveDiagnostics,
  startProject,
  wizardStore,
} from "./api.ts";
import type { WizardUi } from "./api.ts";
import { STEP_TITLES, currentStep, formatBytes, isWindows, percent, visibleSteps, wslView } from "./model.ts";
import type { Detect, Drive, StepId } from "./model.ts";
import "./onboarding.css";

const pill = (s: WizardUi["state"]["steps"][StepId]) =>
  s?.status === "done" ? <StatusPill status="ok">done</StatusPill> : s?.status === "skipped" ? <StatusPill status="neutral">skipped</StatusPill> : s?.status === "failed" ? <StatusPill status="warn">needs attention</StatusPill> : null;

/** The running step: a bar, the last lines, and Cancel (it stops the whole process tree). */
function Running({ ui, label }: { ui: WizardUi; label: string }) {
  const value = percent(ui.progress);
  return (
    <div className="wiz__running" role="status">
      <ProgressBar label={label} {...(value !== undefined ? { value } : {})} />
      <p className="pf-hint">{ui.progress?.text ?? "Starting..."}</p>
      <Button onClick={() => void cancelStep()}>Cancel</Button>
    </div>
  );
}

/** Engine download, compressed (the release in crates/indie-setup/src/engine.lock.json). */
const ENGINE_DOWNLOAD_GB = 2.9;
/** The engine's disk once imported. */
const ENGINE_DISK_GB = 10;

/** One click for the engine and the chosen Fab PDKs, on the chosen drive. Shown until the engine is set up. */
function EverythingCard({ ui, d }: { ui: WizardUi; d: Detect }) {
  const [drives, setDrives] = useState<Drive[]>([]);
  const [drive, setDrive] = useState("");
  const [picked, setPicked] = useState<string[] | null>(null);
  const driveId = useId();
  useEffect(() => {
    loadDrives()
      .then((list) => {
        setDrives(list);
        setDrive((cur) => cur || list[0]?.path || "");
      })
      .catch(() => undefined);
    if (wizardStore.get().pdks.length === 0) void loadPdks();
  }, []);
  if (!isWindows(d.os) || ui.state.steps.engine?.status === "done") return null;
  const wslReady = d.wsl === "ready";
  const chosen = picked ?? ui.pdks.map((p) => p.name);
  const toggle = (name: string) => setPicked(chosen.includes(name) ? chosen.filter((n) => n !== name) : [...chosen, name]);
  const pdkGb = ui.pdks.filter((p) => chosen.includes(p.name)).reduce((sum, p) => sum + p.size_gb, 0);
  const needGb = ENGINE_DISK_GB + pdkGb * 1.2;
  const free = drives.find((x) => x.path === drive)?.free_bytes;
  const tooSmall = free !== undefined && free < needGb * 1024 ** 3;
  return (
    <Card title="Set up everything (recommended)">
      <p>One click installs IndieSilicon's own Linux engine (all the chip tools, one tested version) and the PDKs you tick. Your own Linux distros are not touched. It can be cancelled and resumed.</p>
      {ui.busy === "everything" ? (
        <Running ui={ui} label="Setting up everything" />
      ) : (
        <>
          <div className="wiz__row">
            <label htmlFor={driveId}>Install on</label>
            <select id={driveId} value={drive} onChange={(e) => setDrive(e.target.value)}>
              {drives.map((x) => (
                <option key={x.path} value={x.path}>
                  {x.path} ({formatBytes(x.free_bytes)} free)
                </option>
              ))}
            </select>
          </div>
          <fieldset className="wiz__group">
            <legend>PDKs</legend>
            {ui.pdks.map((p) => (
              <label key={p.name} className="wiz__check">
                <input type="checkbox" checked={chosen.includes(p.name)} onChange={() => toggle(p.name)} />
                {p.title} <span className="pf-hint">{p.node}, about {p.size_gb} GB</span>
              </label>
            ))}
          </fieldset>
          <p className="pf-hint">
            Downloads about {Math.round(ENGINE_DOWNLOAD_GB + pdkGb)} GB and needs about {Math.round(needGb)} GB free{drive ? ` on ${drive}` : ""}. More PDKs can be added later in the PDK step.
          </p>
          {tooSmall && <Notice kind="warn" title={`${drive} does not have enough free space.`} />}
          <div className="wiz__actions">
            <Button variant="primary" disabled={ui.busy !== null || !wslReady || tooSmall} onClick={() => void setupEverything(drive || null, chosen)}>
              Set up everything
            </Button>
            {!wslReady && <span className="pf-hint">Turn on WSL2 first (the step on the left).</span>}
          </div>
        </>
      )}
    </Card>
  );
}

function SkipButton({ id, disabled }: { id: StepId; disabled: boolean }) {
  return (
    <Button variant="ghost" disabled={disabled} onClick={() => void markStep(id, "skipped", "Skipped for now")}>
      Skip for now
    </Button>
  );
}

function CheckStep({ ui, d }: { ui: WizardUi; d: Detect }) {
  const found = d.doctor.tools.filter((t) => t.found).length;
  return (
    <Card title={STEP_TITLES.check}>
      <KeyValueList
        items={[
          { label: "System", value: `${d.os} (${d.arch})` },
          { label: "Tools found", value: `${found} of ${d.doctor.tools.length}` },
          { label: "Docker", value: d.docker ? `running, version ${d.docker}` : "not running or not installed" },
          ...(isWindows(d.os) ? [{ label: "WSL2", value: d.wsl === "ready" ? "on" : "not on yet" }] : []),
        ]}
      />
      <BackendList backends={d.doctor.backends} />
      <p className="pf-hint">Simulation needs only a Verilog simulator. Synthesis, formal checks and the chip flow need the tools in the next steps.</p>
      <div className="wiz__actions">
        <Button variant="primary" onClick={() => void markStep("check", "done")}>
          Continue
        </Button>
        <Button disabled={ui.detecting} onClick={() => void refreshDetect()}>
          <icons.RefreshCw size={14} aria-hidden="true" /> Check again
        </Button>
      </div>
    </Card>
  );
}

function ToolsStep({ ui, d }: { ui: WizardUi; d: Detect }) {
  const busy = ui.busy === "tools";
  return (
    <Card title={STEP_TITLES.tools}>
      <p>
        IndieSilicon can install the open-source tools it needs (Yosys, Icarus Verilog, Verilator, SymbiYosys and more, the OSS CAD Suite) into your user folder. Version {d.tools?.pinned_version ?? "pinned"}.
        About 600 MB to download and 2 GB on disk. It is checked against a fixed hash and never run as an installer.
      </p>
      {d.tools?.current && <p>Installed: {d.tools.current.version} ({formatBytes(d.tools.current.size_bytes)}).</p>}
      {busy ? (
        <Running ui={ui} label="Installing tools" />
      ) : (
        <div className="wiz__actions">
          <Button variant="primary" disabled={ui.busy !== null} onClick={() => void installTools()}>
            <icons.ArrowDownToLine size={14} aria-hidden="true" /> {d.tools?.current ? "Reinstall tools" : "Install tools"}
          </Button>
          {d.tools?.up_to_date && (
            <Button onClick={() => void markStep("tools", "done", `Version ${d.tools?.pinned_version ?? ""}`)}>Continue</Button>
          )}
          <SkipButton id="tools" disabled={ui.busy !== null} />
        </div>
      )}
    </Card>
  );
}

function WslStep({ ui, d }: { ui: WizardUi; d: Detect }) {
  const view = wslView(d, ui.state);
  const r = ui.wslResult;
  return (
    <Card title={STEP_TITLES.wsl}>
      {view === "ready" && <Notice kind="ok" title="WSL2 is on." />}
      {view === "enable" && (
        <>
          <p>
            The chip flow (OpenROAD, KLayout, PDKs) runs in a small Linux system inside Windows, called WSL2. Turning it on changes Windows features and <strong>needs one restart of Windows</strong>. The wizard keeps your place: after the restart, open IndieSilicon again and it continues from here.
          </p>
          <p className="pf-hint">Nothing is changed until you press the button. Windows may ask for administrator permission.</p>
          {ui.busy === "wsl" ? (
            <Running ui={ui} label="Turning on WSL2" />
          ) : (
            <div className="wiz__actions">
              <Button variant="primary" disabled={ui.busy !== null} onClick={() => void enableWsl()}>
                Turn on WSL2
              </Button>
              <SkipButton id="wsl" disabled={ui.busy !== null} />
            </div>
          )}
          {r && !r.ok && (
            <Notice kind="error" title={r.needs_admin ? "Windows needs administrator rights for this." : "WSL2 could not be turned on."} next={r.needs_admin ? "Open a terminal as administrator and run: wsl --install --no-distribution" : "Details are below."}>
              <pre className="wiz__output">{r.output}</pre>
            </Notice>
          )}
        </>
      )}
      {view === "restart" && (
        <>
          <Notice kind="warn" title="Restart Windows to finish turning on WSL2." next="Save your work, restart, then open IndieSilicon again. This wizard continues here." />
          <div className="wiz__actions">
            <Button variant="primary" disabled={ui.detecting} onClick={() => void refreshDetect()}>
              <icons.RefreshCw size={14} aria-hidden="true" /> I restarted, check again
            </Button>
            <SkipButton id="wsl" disabled={false} />
          </div>
        </>
      )}
    </Card>
  );
}

function EngineStep({ ui, d }: { ui: WizardUi; d: Detect }) {
  const [rootfs, setRootfs] = useState("");
  const [version, setVersion] = useState("");
  const [image, setImage] = useState(getSettings().docker_image);
  const rid = useId();
  const vid = useId();
  const iid = useId();
  const busy = ui.busy === "engine";
  const wslOk = isWindows(d.os) && d.wsl === "ready";
  return (
    <Card title={STEP_TITLES.engine}>
      <p>
        The engine is the Linux toolbox for the chip flow. It is optional: simulating and synthesizing work without it. Add it from a rootfs archive (WSL2) or from a Docker image. Your projects are never touched when the engine changes, and the previous engine is kept so you can roll back.
      </p>
      {d.engine.current && <p>Current engine: {d.engine.current.name}.</p>}
      {busy ? (
        <Running ui={ui} label="Adding the engine" />
      ) : (
        <>
          {wslOk && (
            <fieldset className="wiz__group">
              <legend>From a rootfs archive (WSL2)</legend>
              <div className="wiz__row">
                <label htmlFor={rid}>Archive</label>
                <input id={rid} value={rootfs} readOnly placeholder="No file chosen" />
                <Button onClick={() => void pickRootfs().then((p) => p && setRootfs(p))}>Choose file</Button>
              </div>
              <div className="wiz__row">
                <label htmlFor={vid}>Version name</label>
                <input id={vid} value={version} onChange={(e) => setVersion(e.target.value)} placeholder="2026.12.01-1" />
                <Button variant="primary" disabled={ui.busy !== null || !rootfs || !version.trim()} onClick={() => void importEngine(rootfs, version.trim())}>
                  Import
                </Button>
              </div>
            </fieldset>
          )}
          <fieldset className="wiz__group">
            <legend>From a Docker image</legend>
            <div className="wiz__row">
              <label htmlFor={iid}>Image</label>
              <input id={iid} value={image} onChange={(e) => setImage(e.target.value)} placeholder="registry/name:tag (pin a tag, not latest)" />
              <Button variant="primary" disabled={ui.busy !== null || !d.docker || !image.trim()} onClick={() => void pullEngine(image.trim())}>
                Pull
              </Button>
            </div>
            {!d.docker && <p className="pf-hint">Docker is not running, so this option is off.</p>}
          </fieldset>
          <div className="wiz__actions">
            {d.engine.current && <Button onClick={() => void markStep("engine", "done", d.engine.current?.name ?? null)}>Continue</Button>}
            <SkipButton id="engine" disabled={ui.busy !== null} />
          </div>
        </>
      )}
    </Card>
  );
}

function PdkStep({ ui }: { ui: WizardUi }) {
  useEffect(() => {
    if (wizardStore.get().pdks.length === 0) void loadPdks();
  }, []);
  const busy = ui.busy === "pdk";
  return (
    <Card title={STEP_TITLES.pdk}>
      <p>A PDK is the foundry data a chip design is built on. They are large and optional; you can add one later with <code>indie pdk install</code>. Installing needs the engine from the previous step.</p>
      {busy && <Running ui={ui} label="Installing the PDK" />}
      <ul className="wiz__pdks">
        {ui.pdks.map((p) => (
          <li key={p.name}>
            <div>
              <strong>{p.title}</strong> <span className="pf-hint">{p.node}, {p.class_label}, about {p.size_gb} GB</span>
            </div>
            {p.installed ? (
              <StatusPill status="ok">installed</StatusPill>
            ) : (
              <Button disabled={ui.busy !== null} onClick={() => void installPdk(p.name)}>
                Install<span className="sr-only"> {p.name}</span>
              </Button>
            )}
          </li>
        ))}
      </ul>
      {!busy && (
        <div className="wiz__actions">
          <Button variant="primary" onClick={() => void markStep("pdk", "done")}>
            Continue
          </Button>
          <SkipButton id="pdk" disabled={ui.busy !== null} />
        </div>
      )}
    </Card>
  );
}

function ProjectStep() {
  return (
    <Card title={STEP_TITLES.project}>
      <p>Start from the counter sample: a small design with a testbench that simulates in seconds. Pick a folder and a name in the next window.</p>
      <div className="wiz__actions">
        <Button variant="primary" onClick={() => void startProject()}>
          <icons.Plus size={14} aria-hidden="true" /> Create the sample project
        </Button>
        <SkipButton id="project" disabled={false} />
      </div>
    </Card>
  );
}

function DoneStep({ ui }: { ui: WizardUi }) {
  const u = ui.update;
  return (
    <Card title={STEP_TITLES.done}>
      <p>Setup is finished. You can open this wizard again from the command palette (Ctrl+K, Set up IndieSilicon).</p>
      <p className="pf-hint">Local assistant: set up later in the Assistant panel. It is a separate download and is not part of the installer.</p>
      <div className="wiz__actions">
        <Button variant="primary" onClick={() => void finishWizard()}>
          Finish
        </Button>
        <Button onClick={() => void checkUpdates()}>Check for updates</Button>
      </div>
      {u && !u.configured && <p className="pf-hint">This build has no update channel. Updates come with the installer from the releases page.</p>}
      {u?.configured && !u.available && <Notice kind="ok" title="You have the latest version." />}
      {u?.available && (
        <Notice kind="info" title={`Version ${u.version ?? ""} is available.`} action={<Button onClick={() => void installUpdate()}>Install and restart</Button>}>
          Your projects, settings and engine are not touched by an update.
        </Notice>
      )}
    </Card>
  );
}

function Diagnostics({ ui }: { ui: WizardUi }) {
  const [sources, setSources] = useState(false);
  const id = useId();
  return (
    <Card title="Having trouble?">
      <p className="pf-hint">Save a zip with versions, tool check results, WSL and Docker status, disk and memory. Your name, home folder, e-mail addresses and keys are replaced. Nothing is sent anywhere.</p>
      <div className="wiz__actions">
        <input id={id} type="checkbox" checked={sources} onChange={(e) => setSources(e.target.checked)} />
        <label htmlFor={id}>Include my project's source files</label>
        <Button onClick={() => void saveDiagnostics(sources)}>Save diagnostics</Button>
      </div>
      {ui.diag && (
        <Notice kind="ok" title={`Saved ${ui.diag.entries.length} files (${formatBytes(ui.diag.bytes)}).`}>
          <code className="wiz__path">{ui.diag.path}</code>
          <p className="pf-hint">Look through the files before you attach the zip to a bug report.</p>
        </Notice>
      )}
    </Card>
  );
}

export function WizardView() {
  const ui = useStore(wizardStore);
  const [picked, setPicked] = useState<StepId | null>(null);
  useEffect(() => {
    if (!wizardStore.get().loaded) void loadWizard();
  }, []);

  const d = ui.detect;
  const os = d?.os ?? "";
  const steps = visibleSteps(os);
  const current: StepId = picked ?? currentStep(ui.state, os);

  let panel = <p className="pf-hint">Looking at this computer...</p>;
  if (d) {
    switch (current) {
      case "check":
        panel = <CheckStep ui={ui} d={d} />;
        break;
      case "tools":
        panel = <ToolsStep ui={ui} d={d} />;
        break;
      case "wsl":
        panel = <WslStep ui={ui} d={d} />;
        break;
      case "engine":
        panel = <EngineStep ui={ui} d={d} />;
        break;
      case "pdk":
        panel = <PdkStep ui={ui} />;
        break;
      case "project":
        panel = <ProjectStep />;
        break;
      case "done":
        panel = <DoneStep ui={ui} />;
        break;
    }
  }

  return (
    <div className="wiz">
      <header className="wiz__head">
        <Logo size={32} />
        <h2 className="wiz__title">Set up IndieSilicon</h2>
        <Button variant="ghost" disabled={ui.busy !== null} onClick={() => void finishWizard()}>
          Not now
        </Button>
      </header>
      {ui.error && <Notice kind="error" title={ui.error} />}
      <div className="wiz__body">
        <nav aria-label="Setup steps">
          <ol className="wiz__steps">
            {steps.map((s) => (
              <li key={s}>
                <button type="button" className="wiz__step" aria-current={s === current ? "step" : undefined} disabled={ui.busy !== null} onClick={() => setPicked(s === currentStep(ui.state, os) ? null : s)}>
                  <span>{STEP_TITLES[s]}</span>
                  {pill(ui.state.steps[s])}
                </button>
              </li>
            ))}
          </ol>
        </nav>
        <div className="wiz__main">
          {d && <EverythingCard ui={ui} d={d} />}
          {panel}
          <Diagnostics ui={ui} />
        </div>
      </div>
    </div>
  );
}
