import { useEffect, useState } from "react";

import { useStore } from "../../core/store.ts";
import type { DoctorReport } from "../../ipc/types.ts";
import { Button, Card, ProgressBar, icons } from "../../ui/index.ts";
import { BackendList, ToolTable } from "../doctor/ToolTable.tsx";
import { Notice } from "../panel/Notice.tsx";
import { useProjectRoot } from "../project/api.ts";
import { settingsStore } from "./api.ts";
import { settingsBridge } from "./bridge.ts";

/**
 * Doctor results with the current settings. Re-checking builds a fresh toolchain on the Rust
 * side, so a changed WSL distro, Docker image or tool directory shows up here at once. It runs
 * once on open and again after every save.
 */
export function DoctorSection() {
  const root = useProjectRoot();
  const savedCount = useStore(settingsStore, (s) => s.savedCount);
  const [recheck, setRecheck] = useState(0);
  // Each probe is identified by what it was asked for; a result for an older request is stale.
  const requestKey = `${root ?? ""}|${savedCount}|${recheck}`;
  const [result, setResult] = useState<{ key: string; report: DoctorReport | null; error: string | null } | null>(null);

  useEffect(() => {
    let cancelled = false;
    settingsBridge
      .doctor(root)
      .then((report) => !cancelled && setResult({ key: requestKey, report, error: null }))
      .catch((e: unknown) => !cancelled && setResult({ key: requestKey, report: null, error: e instanceof Error ? e.message : String(e) }));
    return () => {
      cancelled = true;
    };
  }, [root, requestKey]);

  const loading = result?.key !== requestKey;
  const report = result?.report ?? null;
  const error = result?.error ?? null;

  return (
    <Card
      title="Doctor"
      actions={
        <Button onClick={() => setRecheck((n) => n + 1)} disabled={loading}>
          <icons.RefreshCw size={14} aria-hidden="true" />
          {loading ? "Checking..." : "Re-check"}
        </Button>
      }
    >
      {error && (
        <Notice kind="error" title="The tools could not be checked." next="Press Re-check. If it keeps failing, check the WSL distro and Docker image above.">
          {error}
        </Notice>
      )}
      {report && (
        <div className="settings__doctor">
          <BackendList backends={report.backends} testId="doctor-backends" />
          <ToolTable tools={report.tools} />
        </div>
      )}
      {!report && !error && (
        <>
          <ProgressBar label="Probing tools" />
          <p className="pf-hint">Probing tools (WSL calls can take a few seconds)...</p>
        </>
      )}
    </Card>
  );
}
