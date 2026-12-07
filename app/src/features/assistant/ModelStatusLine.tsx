import { Button, StatusPill, icons } from "../../ui/index.ts";
import { openModelManager, useModel } from "./api.ts";
import { notConnected, privacyLine, stateOf } from "./view.ts";

/** The Model button: choose the model, download one, or check the setup. Sits in the AI panel's header. */
export function ModelButton() {
  return (
    <Button variant="ghost" onClick={openModelManager} title="Choose the model, download one, or check the setup">
      Model
    </Button>
  );
}

/**
 * The AI panel's model line, only when something needs attention: the model cannot answer yet, Ollama is
 * being started, or questions go to a remote server. When the model is ready it takes no space (the header
 * names the model).
 */
export function ModelStatusLine() {
  const status = useModel((s) => s.status);
  const error = useModel((s) => s.statusError);
  const autostart = useModel((s) => s.autostart);
  if (!status) {
    return error ? (
      <div className="asst-line" data-testid="asst-model-line">
        <span className="asst-muted">The assistant status could not be read: {error}</span>
      </div>
    ) : null;
  }
  const state = stateOf(status);
  const remote = status.provider === "local" && status.local.state === "endpoint_not_allowed";
  const starting = autostart.starting && status.local.state === "ollama_not_running";
  const note = state.tone !== "ok" ? autostart.note : null;
  // No model at all: the AI panel shows its own "Choose a model" state.
  if ((state.tone === "ok" && !remote) || notConnected(status)) return null;
  return (
    <div className="asst-line" data-testid="asst-model-line">
      <div className="asst-line__row">
        <StatusPill status={starting ? "info" : state.tone}>{starting ? "Starting Ollama..." : state.text}</StatusPill>
        {!starting && state.tone !== "ok" && (
          <Button variant="ghost" onClick={openModelManager}>
            Fix
          </Button>
        )}
      </div>
      {note && <p className="asst-line__privacy">{note}</p>}
      {remote && (
        <p className="asst-line__privacy">
          <icons.ShieldCheck size={12} aria-hidden="true" />
          {privacyLine(status)}
        </p>
      )}
    </div>
  );
}
