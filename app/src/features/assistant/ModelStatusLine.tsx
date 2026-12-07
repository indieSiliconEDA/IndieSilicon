import { Button, StatusPill } from "../../ui/index.ts";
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
 * The AI panel's model line, only when something needs attention: the model cannot answer yet, or Ollama is
 * being started. When the model is ready it takes no space (the header names the model; a remote server the
 * user allowed is shown in the model manager).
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
  const starting = autostart.starting && status.local.state === "ollama_not_running";
  // No model at all: the AI panel shows its own "Choose a model" state.
  if (state.tone === "ok" || notConnected(status)) return null;
  // A remote address the user has not allowed: say that it is not contacted.
  const note = status.local.state === "endpoint_not_allowed" ? privacyLine(status) : autostart.note;
  return (
    <div className="asst-line" data-testid="asst-model-line">
      <div className="asst-line__row">
        <StatusPill status={starting ? "info" : state.tone}>{starting ? "Starting Ollama..." : state.text}</StatusPill>
        {!starting && (
          <Button variant="ghost" onClick={openModelManager}>
            Fix
          </Button>
        )}
      </div>
      {note && <p className="asst-line__privacy">{note}</p>}
    </div>
  );
}
