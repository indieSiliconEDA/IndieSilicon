import { useEffect } from "react";

import { createStore, useStore } from "../../core/store.ts";
import { api } from "../../ipc/index.ts";
import type { DoctorReport } from "../../ipc/index.ts";
import { Button, Card, ProgressBar, StatusPill, icons } from "../../ui/index.ts";
import { Notice } from "../panel/Notice.tsx";
import { BackendList, ToolTable } from "./ToolTable.tsx";

interface DoctorState {
  report: DoctorReport | null;
  loading: boolean;
  error: string | null;
}

const doctorStore = createStore<DoctorState>({ report: null, loading: false, error: null });

async function refreshDoctor(): Promise<void> {
  if (doctorStore.get().loading) return;
  doctorStore.set((s) => ({ ...s, loading: true, error: null }));
  try {
    const report = await api.doctor();
    doctorStore.set({ report, loading: false, error: null });
  } catch (e) {
    doctorStore.set((s) => ({ ...s, loading: false, error: e instanceof Error ? e.message : String(e) }));
  }
}

export function DoctorView() {
  const { report, loading, error } = useStore(doctorStore);
  useEffect(() => {
    void refreshDoctor();
  }, []);
  const missing = report ? report.tools.filter((t) => !t.found).length : 0;

  return (
    <div className="doc ui-scope">
      <div className="doc__head">
        <h2 className="doc__title">Doctor</h2>
        <Button onClick={() => void refreshDoctor()} disabled={loading}>
          <icons.RefreshCw size={14} aria-hidden="true" />
          {loading ? "Checking..." : "Check again"}
        </Button>
      </div>
      {error && (
        <Notice kind="error" title="The tools could not be checked." next="Check again. If it keeps failing, restart the app." action={<Button onClick={() => void refreshDoctor()}>Check again</Button>}>
          {error}
        </Notice>
      )}
      {report && (
        <>
          <div className="doc__sum">
            <StatusPill status={missing === 0 ? "ok" : "warn"}>{missing === 0 ? "All tools found" : `${missing} missing`}</StatusPill>
            <span>
              {report.tools.length - missing} of {report.tools.length} tools found
            </span>
          </div>
          <Card title="Backends">
            <BackendList backends={report.backends} />
          </Card>
          <Card title="Tools">
            <ToolTable tools={report.tools} full />
          </Card>
        </>
      )}
      {!report && !error && (
        <>
          <ProgressBar label="Probing tools" />
          <p className="doc__sum">Probing tools (WSL calls can take a few seconds)...</p>
        </>
      )}
    </div>
  );
}
