import { Button, StatusPill, icons } from "../../ui/index.ts";
import { openModelManager, useModel } from "./api.ts";
import { notConnected, privacyLine, providerName, stateOf } from "./view.ts";

/** Which model answers, whether it is reachable, and where the questions go. Always visible in the AI panel. */
export function ModelStatusLine() {
  const status = useModel((s) => s.status);
  const error = useModel((s) => s.statusError);
  if (!status) {
    return (
      <div className="asst-line" data-testid="asst-model-line">
        <span className="asst-muted">{error ? `The assistant status could not be read: ${error}` : "Checking the assistant model..."}</span>
        <Button variant="ghost" onClick={openModelManager}>
          Model
        </Button>
      </div>
    );
  }
  const state = stateOf(status);
  return (
    <div className="asst-line" data-testid="asst-model-line">
      <div className="asst-line__row">
        <span className="asst-line__who">
          <strong>{providerName(status)}</strong> {!notConnected(status) && <span className="asst-mono">{status.model || "(no model chosen)"}</span>}
        </span>
        <StatusPill status={state.tone}>{state.text}</StatusPill>
        <Button variant="ghost" onClick={openModelManager} title="Choose the model, download one, or check the setup">
          Model
        </Button>
      </div>
      <p className="asst-line__privacy">
        <icons.ShieldCheck size={12} aria-hidden="true" />
        {privacyLine(status)}
      </p>
    </div>
  );
}
