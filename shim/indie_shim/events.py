"""The event stream: one JSON object per line, schema = `indie_flow::FlowEvent`."""

from __future__ import annotations

import json
import os
import sys
import threading
import math
from decimal import Decimal
from typing import Any, Dict, Optional, TextIO


def jsonable(value: Any) -> Any:
    """LibreLane metrics hold Decimals and paths; make them JSON."""
    if isinstance(value, Decimal):
        if not value.is_finite():
            return str(value).lower().replace("infinity", "inf")
        return int(value) if value == value.to_integral_value() and abs(value) < 2**53 else float(value)
    if isinstance(value, float) and not math.isfinite(value):
        # JSON has no Infinity/NaN, and `timing__setup_r2r__ws` is `inf` when a corner has
        # no register-to-register path. Send it as a string; serde would reject the bare token.
        return "nan" if math.isnan(value) else ("inf" if value > 0 else "-inf")
    if isinstance(value, bool) or value is None or isinstance(value, (int, float, str)):
        return value
    if isinstance(value, dict):
        return {str(k): jsonable(v) for k, v in value.items()}
    if isinstance(value, (list, tuple, set)):
        return [jsonable(v) for v in value]
    return str(value)



class EventWriter:
    """Writes events to a stream that nothing else writes to.

    LibreLane and the tools it starts print to stdout. `claim_stdout` duplicates the real
    stdout (fd 1) for events and points fd 1 at stderr, so a stray `print` or a child process
    can never corrupt the JSON lines. The Rust side reads stderr as plain log text.
    """

    def __init__(self, stream: TextIO):
        self._stream = stream
        self._lock = threading.Lock()

    @classmethod
    def claim_stdout(cls) -> "EventWriter":
        sys.stdout.flush()
        stream = os.fdopen(os.dup(1), "w", encoding="utf-8", buffering=1, newline="\n")
        os.dup2(2, 1)
        sys.stdout = sys.stderr
        return cls(stream)

    def emit(self, event: Dict[str, Any]) -> None:
        try:
            line = json.dumps(event, ensure_ascii=False, separators=(",", ":"), default=str, allow_nan=False)
        except ValueError:  # a bare NaN/Infinity: serde_json would reject the line
            line = json.dumps(jsonable(event), ensure_ascii=False, separators=(",", ":"))
        with self._lock:
            self._stream.write(line + "\n")
            self._stream.flush()

    # Typed helpers. They keep the field names in one place (the schema is FlowEvent).

    def flow_started(self, flow: str, run_dir: str, steps: list) -> None:
        self.emit({"event": "flow_started", "flow": flow, "run_dir": run_dir, "steps": steps})

    def step_started(self, step_id: str) -> None:
        self.emit({"event": "step_started", "id": step_id})

    def step_log(self, step_id: str, line: str) -> None:
        self.emit({"event": "step_log", "id": step_id, "line": line})

    def step_finished(
        self,
        step_id: str,
        state: str,
        duration_ms: int,
        metrics: Optional[Dict[str, Any]] = None,
    ) -> None:
        ev: Dict[str, Any] = {
            "event": "step_finished",
            "id": step_id,
            "state": state,
            "duration_ms": int(duration_ms),
        }
        if metrics:
            ev["metrics"] = metrics
        self.emit(ev)

    def diagnostic(self, step_id: str, diagnostic: Dict[str, Any]) -> None:
        self.emit({"event": "diagnostic", "id": step_id, "diagnostic": diagnostic})

    def artifact(self, step_id: str, kind: str, path: str) -> None:
        self.emit({"event": "artifact", "id": step_id, "kind": kind, "path": path})

    def flow_finished(self, ok: bool, cancelled: bool, summary: str) -> None:
        self.emit(
            {"event": "flow_finished", "ok": ok, "cancelled": cancelled, "summary": summary}
        )
