import { useEffect, useRef, useState } from "react";

import { maximisedStore, toggleMaximised } from "../../core/layout.ts";
import { tabsStore } from "../../core/tabs.ts";
import { runCommand } from "../../core/registry.ts";
import { useStore } from "../../core/store.ts";
import type { TabDescriptor } from "../../core/registry.ts";
import { Button, EmptyState, icons } from "../../ui/index.ts";
import { getProjectRoot } from "../project/api.ts";
import { clearNotice, publishView, setNotice, useWaveforms } from "./api.ts";
import type { WaveformView } from "./api.ts";
import { VIEWER_URL, waveformBridge } from "./bridge.ts";
import type { WaveformFile } from "./bridge.ts";
import { HOST_NS, createControl, iframeTransport } from "./control.ts";
import { formatTicks, parseTimeToTicks } from "./time.ts";

import "../viewer-chrome.css";
import "./waveform.css";

type Phase = { kind: "checking" } | { kind: "missing" } | { kind: "error"; message: string } | { kind: "ready"; file: WaveformFile };

/** One viewer: Surfer in an iframe, with a thin toolbar. The control API lives in api.ts / control.ts. */
export function WaveformTab({ tab }: { tab: TabDescriptor }) {
  const path = String(tab.params?.["path"] ?? "");
  const [phase, setPhase] = useState<Phase>({ kind: "checking" });
  const [loading, setLoading] = useState(true);
  const [view, setView] = useState<WaveformView | null>(null);
  const iframe = useRef<HTMLIFrameElement | null>(null);
  const [goto, setGoto] = useState("");
  // "Check again" / "Try again": the same steps, run once more.
  const [attempt, setAttempt] = useState(0);
  const maximised = useStore(maximisedStore) !== null;
  const notice = useWaveforms((s) => (s.notice?.tabId === tab.id ? s.notice : null));
  // A background tab is kept mounted but hidden. Surfer started at width 0 keeps a squeezed side
  // panel for good, so the viewer starts the first time this tab is shown.
  const hidden = useStore(tabsStore, (s) => s.activeId !== null && s.activeId !== tab.id);
  const [shown, setShown] = useState(!hidden);
  useEffect(() => {
    if (!hidden) setShown(true);
  }, [hidden]);

  // 1. Is the viewer installed, and may we serve this file?
  useEffect(() => {
    if (!path) return;
    let cancelled = false;
    setPhase({ kind: "checking" });
    void (async () => {
      try {
        if (!(await waveformBridge.viewerAvailable())) {
          if (!cancelled) setPhase({ kind: "missing" });
          return;
        }
        const root = getProjectRoot();
        if (!root) throw new Error("no project is open");
        const file = await waveformBridge.open(root, path);
        if (!cancelled) setPhase({ kind: "ready", file });
      } catch (e) {
        if (!cancelled) setPhase({ kind: "error", message: e instanceof Error ? e.message : String(e) });
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [path, attempt]);

  // F pressed inside the viewer: its host page posts "fit" (keys inside the frame never reach this page).
  useEffect(() => {
    if (!view) return;
    const onMessage = (e: MessageEvent) => {
      const d = e.data as { ns?: string; kind?: string } | null;
      if (e.source === iframe.current?.contentWindow && d?.ns === HOST_NS && d.kind === "fit") void view.control.zoomToFit().catch(() => undefined);
    };
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, [view]);

  // 2. Once the iframe exists: connect the control, publish it, load the file.
  const file = phase.kind === "ready" && shown ? phase.file : null;
  useEffect(() => {
    const el = iframe.current;
    if (!file || !el) return;
    const control = createControl(iframeTransport(el));
    // Surfer opens empty; show the testbench's own signals so the first look is not a blank viewer.
    const loaded = control.load(waveformBridge.urlFor(file)).then(async () => {
      try {
        await control.addSignals(await waveformBridge.topSignals(file));
      } catch {
        /* an empty viewer is still usable */
      }
    });
    const v: WaveformView = { tabId: tab.id, file, control, loaded };
    const unpublish = publishView(v);
    setView(v);
    setLoading(true);
    loaded.then(
      () => setLoading(false),
      (e: unknown) => {
        setLoading(false);
        setNotice(tab.id, e instanceof Error ? e.message : String(e), true);
      },
    );
    return () => {
      unpublish();
      control.dispose();
      setView(null);
    };
  }, [file, tab.id]);

  // Esc restores the dock and the inspector (a key pressed inside the Surfer frame never reaches the page; the button works there).
  useEffect(() => {
    if (!maximised) return;
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && toggleMaximised();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [maximised]);
  // Closing the viewer never leaves the dock hidden.
  useEffect(() => () => void (maximisedStore.get() && toggleMaximised()), []);

  const run = (action: () => Promise<unknown>) => {
    clearNotice();
    action().catch((e: unknown) => setNotice(tab.id, e instanceof Error ? e.message : String(e), true));
  };

  const goToTime = () => {
    if (!view || !goto.trim()) return;
    run(async () => {
      const ticks = parseTimeToTicks(goto, view.file.timescale);
      await view.control.setCursor(ticks);
      await view.control.scrollTo(ticks);
      setNotice(tab.id, `Cursor at ${formatTicks(ticks, view.file.timescale)}`);
    });
  };

  if (!path) {
    return (
      <div
      className="wf vw ui-scope"
      onKeyDown={(e) => {
        const typing = e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement;
        if (!typing && !e.ctrlKey && !e.altKey && !e.metaKey && (e.key === "f" || e.key === "F")) {
          e.preventDefault();
          fit();
        }
      }}
    >
        <div className="vw-state">
          <EmptyState
            icon={<icons.AudioWaveform size={32} />}
            title="No waveform selected"
            hint="A simulation writes a waveform file. Run one, then open its waves from the Runs panel."
            action={<Button variant="primary" onClick={() => void runCommand("run.sim")}>Run simulation</Button>}
          />
        </div>
      </div>
    );
  }
  if (phase.kind === "missing") {
    return (
      <div className="wf vw ui-scope">
        <div className="vw-state">
          <EmptyState
            icon={<icons.AudioWaveform size={32} />}
            title="The waveform viewer is not installed"
            hint="Surfer is downloaded, not committed (it is 15 MB). Run this in the app folder, then check again."
            action={
              <div className="wf__action">
                <code className="vw-state__detail">npm run fetch:surfer</code>
                <Button variant="primary" onClick={() => setAttempt((n) => n + 1)}>
                  <icons.RefreshCw size={14} aria-hidden="true" /> Check again
                </Button>
              </div>
            }
          />
        </div>
      </div>
    );
  }
  if (phase.kind === "error") {
    return (
      <div className="wf vw ui-scope">
        <div className="vw-state vw-state--error">
          <EmptyState
            icon={<icons.CircleAlert size={32} />}
            title="Cannot open this waveform"
            hint="Check that the file still exists in the project, then try again."
            action={
              <div className="wf__action">
                <pre className="vw-state__detail">{phase.message}</pre>
                <Button variant="primary" onClick={() => setAttempt((n) => n + 1)}>
                  <icons.RefreshCw size={14} aria-hidden="true" /> Try again
                </Button>
              </div>
            }
          />
        </div>
      </div>
    );
  }

  const ready = !!view && !loading;
  // F fits the waveform: from the toolbar here, or from inside the viewer (its host page posts "fit").
  const fit = () => view && run(() => view.control.zoomToFit());
  return (
    <div className="wf vw ui-scope">
      <div className="vw-bar" role="toolbar" aria-label="Waveform">
        <icons.AudioWaveform size={16} aria-hidden="true" />
        <span className="vw-bar__title" title={file?.rel}>
          {file?.rel ?? path}
        </span>
        {file?.timescale ? <span className="vw-dim">{file.timescale}/tick</span> : null}
        <span className="vw-spacer" />
        <input
          className="vw-input wf__goto"
          placeholder="Go to 200ns"
          aria-label="Go to time"
          value={goto}
          onChange={(e) => setGoto(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && goToTime()}
        />
        <Button disabled={!ready} onClick={goToTime}>
          <icons.ArrowRight size={14} aria-hidden="true" />
          Go
        </Button>
        <span className="vw-sep" aria-hidden="true" />
        <Button variant="ghost" aria-pressed={maximised} title="Hide the dock and the inspector (Esc restores them)" onClick={toggleMaximised}>
          {maximised ? <icons.Minimize2 size={14} aria-hidden="true" /> : <icons.Maximize2 size={14} aria-hidden="true" />}
          {maximised ? "Restore panels" : "Maximise viewer"}
        </Button>
        <Button variant="ghost" disabled={!ready} onClick={fit} title="Fit the whole waveform (F)">
          <icons.Maximize size={14} aria-hidden="true" />
          Fit
        </Button>
        <Button variant="ghost" disabled={!ready} onClick={() => view && run(() => view.control.reload())}>
          <icons.RefreshCw size={14} aria-hidden="true" />
          Reload
        </Button>
        <Button variant="ghost" disabled={!ready} onClick={() => view && run(() => view.control.clear())}>
          <icons.Eraser size={14} aria-hidden="true" />
          Clear signals
        </Button>
      </div>
      {(loading || notice) && (
        <div className={`vw-notice${notice?.error ? " vw-notice--error" : ""}`} role="status">
          {notice?.error ? <icons.CircleAlert size={14} aria-hidden="true" /> : loading && !notice ? <icons.LoaderCircle size={14} className="vw-spin" aria-hidden="true" /> : <icons.Info size={14} aria-hidden="true" />}
          {notice ? notice.text : phase.kind === "checking" ? "Starting the viewer..." : "Loading the waveform..."}
        </div>
      )}
      {phase.kind === "ready" && shown && <iframe ref={iframe} className="wf__frame" title="Waveform viewer" src={VIEWER_URL} />}
    </div>
  );
}
