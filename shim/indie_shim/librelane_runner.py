"""Drives LibreLane 3.x through its Python API and reports progress as FlowEvent JSON lines.

Design (ADR-015):

* The flow, its steps, gating, `from`/`to`/`skip` and the run directory layout all come from
  LibreLane itself: the shim builds `librelane.flows.Classic` and calls `Flow.start`.
* Per-step events come from wrapping `Step.start` (the one method every step goes through) and
  from a logging handler on LibreLane's logger. Nothing is scraped from the CLI's output.
* "Run from step X" starts the flow with the state that the step before X wrote in an earlier
  run (`--resume-from`), because `Flow.start(frm=X)` alone would use the *last* state of a
  run.
* Metrics are sent raw (LibreLane's own names) under `metrics.extra`; the Rust side owns the
  one mapping table (`indie_flow::LIBRELANE_METRICS`).

The module imports nothing from LibreLane at import time, so the tests can run it against a
fake `librelane` package.
"""

from __future__ import annotations

import argparse
import hashlib
import inspect
import json
import logging
import math
import os
import re
import signal
import shutil
import sys
import threading
import time
import types
from decimal import Decimal
from typing import Any, Dict, Iterable, List, Optional, Tuple

from . import PROTOCOL_VERSION
from .env import prepare_environment
from .events import EventWriter, jsonable

FLOW_NAME = "Classic"
LOG_TAIL_LINES = 40
MAX_TOOL_DIAGNOSTICS_PER_STEP = 50
MAX_LIBRELANE_DIAGNOSTICS_PER_STEP = 200
MAX_LOG_LINE = 2000

# LibreLane design format id -> the artifact kinds of `indie_flow::artifact_kind`.
ARTIFACT_KINDS = {
    "nl": "netlist",
    "pnl": "netlist",
    "logical_nl": "netlist",
    "def": "def",
    "odb": "odb",
    "sdc": "sdc",
    "lef": "lef",
    "spef": "spef",
    "gds": "gds",
    "klayout_gds": "gds",
}

class ShimError(Exception):
    """The shim could not do its job (not a failing design)."""


# --------------------------------------------------------------------------- request


class Request:
    def __init__(self, raw: Dict[str, Any]):
        version = raw.get("version", PROTOCOL_VERSION)
        if version != PROTOCOL_VERSION:
            raise ShimError(f"request version {version} is not supported (shim speaks {PROTOCOL_VERSION})")
        try:
            self.config: str = raw["config"]
            self.design_dir: str = raw["design_dir"]
            self.pdk: str = raw["pdk"]
            self.pdk_root: str = raw["pdk_root"]
            self.run_dir: str = raw["run_dir"]
        except KeyError as e:
            raise ShimError(f"request lacks '{e.args[0]}'") from None
        self.std_cell_lib: Optional[str] = raw.get("std_cell_lib") or None
        self.from_step: Optional[str] = raw.get("from") or None
        self.to_step: Optional[str] = raw.get("to") or None
        self.skip: List[str] = list(raw.get("skip") or [])
        self.resume_from: Optional[str] = raw.get("resume_from") or None
        self.flow: str = raw.get("flow") or FLOW_NAME
        self.audit_checkpoint: bool = raw.get("audit_checkpoint", False)
        self.recipe: Optional[Dict[str, Any]] = raw.get("recipe")


def load_request(path: str) -> Request:
    try:
        with open(path, encoding="utf-8") as f:
            raw = json.load(f)
    except (OSError, ValueError) as e:
        raise ShimError(f"cannot read request {path}: {e}") from None
    if not isinstance(raw, dict):
        raise ShimError(f"request {path} is not a JSON object")
    return Request(raw)


# --------------------------------------------------------------------------- LibreLane


def import_librelane():
    """Imports what the shim needs; raises ShimError with advice when LibreLane is missing."""
    try:
        import librelane  # noqa: F401
        from librelane.flows import Flow
        from librelane.state import State
        from librelane.steps import Step
    except ImportError as e:
        raise ShimError(
            f"LibreLane is not installed for {sys.executable} ({e}). Use the IndieSilicon "
            "engine image or a Linux install with `pip install librelane`."
        ) from None
    return Flow, State, Step


def slugify(value: str) -> str:
    """LibreLane's directory naming for a step id (`librelane.common.slugify`)."""
    value = re.sub(r"[^\w\s\-\.]", "", value).strip().lower()
    return re.sub(r"[\s\.]+", "-", value)


def first_paragraph(doc: Optional[str]) -> str:
    if not doc:
        return ""
    lines = []
    for line in doc.strip().splitlines():
        if not line.strip():
            if lines:
                break
            continue
        lines.append(line.strip())
    return " ".join(lines)


def gated_step_ids(flow_cls: Any) -> set:
    """Ids of the steps a `RUN_*` variable can switch off. Those are the optional ones."""
    import fnmatch

    ids = [s.id for s in flow_cls.Steps]
    gated = set()
    for pattern in getattr(flow_cls, "gating_config_vars", {}) or {}:
        for sid in ids:
            if sid == pattern or fnmatch.fnmatch(sid.lower(), pattern.lower()):
                gated.add(sid)
    return gated


def describe_steps(flow_cls: Any) -> List[Dict[str, Any]]:
    gated = gated_step_ids(flow_cls)
    out = []
    for cls in flow_cls.Steps:
        out.append(
            {
                "id": cls.id,
                "name": str(getattr(cls, "name", None) or cls.id),
                "optional": cls.id in gated,
                "description": first_paragraph(cls.__doc__),
            }
        )
    return out


def find_flow_class(Flow: Any, name: str) -> Any:
    cls = Flow.factory.get(name)
    if cls is None:
        raise ShimError(f"LibreLane has no flow named '{name}' (known: {', '.join(Flow.factory.list())})")
    return cls


CHECKPOINT_SETTINGS = {
    "OpenROAD.RepairDesignPostGRT": {"RUN_POST_GRT_DESIGN_REPAIR"},
    "OpenROAD.ResizerTimingPostGRT": {"RUN_POST_GRT_RESIZER_TIMING", "GRT_RESIZER_HOLD_SLACK_MARGIN"},
}


def checkpoint_before(resume_dir: str, step_ids: List[str], from_id: str) -> Tuple[str, str]:
    """The state the step before `from_id` wrote in the run `resume_dir`.

    Walks backwards from `from_id` through the flow order to the nearest step that has a
    directory with a `state_out.json` there (steps gated off in that run have none). Returns
    the state and the id of the step it came from.
    """
    index = step_ids.index(from_id)
    try:
        entries = os.listdir(resume_dir)
    except OSError as e:
        raise ShimError(f"cannot read the earlier run {resume_dir}: {e}") from None
    dirs: Dict[str, str] = {}
    for entry in entries:
        m = re.match(r"^\d+-(.+)$", entry)
        if m and os.path.isfile(os.path.join(resume_dir, entry, "state_out.json")):
            dirs[m.group(1)] = os.path.join(resume_dir, entry)
    for sid in reversed(step_ids[:index]):
        path = dirs.get(slugify(sid))
        if path:
            return os.path.join(path, "state_out.json"), sid
    raise ShimError(
        f"the earlier run {resume_dir} has no results for any step before '{from_id}'. "
        "Resume from a run that contains those steps (for example the last full run)."
    )


def state_before(resume_dir: str, step_ids: List[str], from_id: str, State: Any) -> Tuple[Any, str]:
    path, sid = checkpoint_before(resume_dir, step_ids, from_id)
    with open(path, encoding="utf-8") as f:
        return State.loads(f.read()), sid


def file_digest(path: str) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as file:
        for chunk in iter(lambda: file.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def read_json(path: str) -> Dict[str, Any]:
    with open(path, encoding="utf-8") as file:
        return json.load(file)


def strings(value: Any) -> Iterable[str]:
    if isinstance(value, str):
        yield value
    elif isinstance(value, dict):
        for child in value.values():
            yield from strings(child)
    elif isinstance(value, list):
        for child in value:
            yield from strings(child)


def checkpoint_proof(req: Request, steps: List[str], parent: str, restart: str) -> Dict[str, Any]:
    from librelane.__version__ import __version__ as version

    state_path, step = checkpoint_before(parent, steps, restart)
    state = read_json(state_path)
    state.pop("metrics", None)
    files = {state_path, os.path.join(parent, "config.json"), os.path.join(parent, "resolved.json")}
    parent_root = os.path.realpath(parent)
    for path in strings(state):
        if not os.path.isabs(path) or os.path.commonpath([parent_root, os.path.realpath(path)]) != parent_root:
            raise ShimError("checkpoint references an artifact outside its parent run")
        files.add(path)
    config = read_json(os.path.join(parent, "resolved.json"))
    files.update(path for path in strings(config) if os.path.isabs(path) and os.path.isfile(path))
    for tool in ("openroad", "yosys", "verilator", "python3"):
        path = shutil.which(tool)
        if path is None:
            raise ShimError(f"cannot identify checkpoint tool {tool}")
        files.add(path)
    files.add(__file__)
    return {
        "schema": 2,
        "restart": restart,
        "librelane": version,
        "steps": steps,
        "parent_step": step,
        "pdk": [req.pdk, os.path.realpath(req.pdk_root), req.std_cell_lib],
        "files": {path if path != __file__ else "shim": file_digest(path) for path in sorted(files)},
    }


def validated_checkpoint(req: Request, steps: List[str]) -> None:
    if req.recipe is not None or req.from_step not in CHECKPOINT_SETTINGS or not req.resume_from:
        raise ShimError("restart step is outside the validated checkpoint catalog")
    parent = req.resume_from
    if os.path.commonpath([os.path.realpath(req.design_dir), os.path.realpath(parent)]) != os.path.realpath(req.design_dir):
        raise ShimError("checkpoint is outside its isolated design")
    old = read_json(os.path.join(parent, "config.json"))
    new = read_json(req.config)
    changed = {key for key in old.keys() | new.keys() if old.get(key) != new.get(key)}
    affected = [step for step, keys in CHECKPOINT_SETTINGS.items() if changed & keys]
    reviewed = set().union(*CHECKPOINT_SETTINGS.values())
    if not affected or not changed <= reviewed or any(step not in steps for step in affected):
        raise ShimError("configuration changed before the checkpoint")
    restart = min(affected, key=steps.index)
    if req.from_step != restart:
        raise ShimError("requested checkpoint follows the first affected step")
    proof = read_json(os.path.join(parent, "checkpoint-proof.json"))
    if proof.get(restart) != checkpoint_proof(req, steps, parent, restart):
        raise ShimError("checkpoint artifacts, physical inputs or tool identity changed")


def record_checkpoint(req: Request, value: Dict[str, Any], name: str) -> None:
    with open(os.path.join(req.run_dir, name), "w", encoding="utf-8") as file:
        json.dump(value, file, indent=2)


def recipe_flow(req: Request) -> Tuple[Any, Any, Any]:
    if req.recipe is None:
        Flow, State, Step = import_librelane()
        return find_flow_class(Flow, req.flow), State, Step
    design = os.path.realpath(req.design_dir)
    original_path = sys.path[:]
    # Only the explicitly pinned module may register project steps on this path.
    sys.path[:] = [
        path for path in sys.path
        if os.path.commonpath([design, os.path.realpath(path)]) != design
        or os.path.realpath(path) == os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    ]
    try:
        Flow, State, Step = import_librelane()
        plugin = req.recipe.get("plugin")
        if plugin:
            path = os.path.realpath(plugin["path"])
            if os.path.commonpath([design, path]) != design:
                raise ShimError("recipe plugin is outside the project")
            with open(path, "rb") as file:
                source = file.read(4 * 1024 * 1024 + 1)
            if len(source) > 4 * 1024 * 1024 or hashlib.sha256(source).hexdigest() != plugin["sha256"]:
                raise ShimError("recipe plugin changed after approval")
            name = "_indie_approved_librelane_plugin"
            module = types.ModuleType(name)
            module.__file__ = path
            sys.modules[name] = module
            exec(compile(source, path, "exec"), module.__dict__)
        flow_cls = find_flow_class(Flow, FLOW_NAME)
        substitutions = req.recipe.get("substitutions") or {}
        if substitutions:
            flow_cls = flow_cls.Substitute(substitutions)
        return flow_cls, State, Step
    except (OSError, ImportError, KeyError, ValueError, TypeError) as error:
        raise ShimError(f"cannot load approved LibreLane recipe: {error}") from error
    finally:
        sys.path[:] = original_path


def recipe_config(req: Request, flow_cls: Any) -> str:
    """Normalize legacy 0/1 values only where the active flow declares a Boolean."""
    if req.recipe is None:
        return req.config
    config = read_json(req.config)
    converted = []
    variables = flow_cls.get_all_config_variables
    if isinstance(flow_cls, type) and inspect.isfunction(variables):
        # Older LibreLane versions expose this as an instance method. The
        # method reads the flow and step class definitions before loading config.
        variables = object.__new__(flow_cls).get_all_config_variables
    for variable in variables():
        value = config.get(variable.name)
        if variable.type is bool and type(value) is int and value in (0, 1):
            config[variable.name] = bool(value)
            converted.append(variable.name)
    if not converted:
        return req.config
    name = "recipe-config.json"
    record_checkpoint(req, config, name)
    sys.stderr.write(f"[indie] normalized legacy Boolean settings: {', '.join(sorted(converted))}\n")
    return os.path.join(req.run_dir, name)


# --------------------------------------------------------------------------- observer

TOOL_LINE = re.compile(r"^\s*\[(WARNING|ERROR|WARN)(?:\s+([A-Z]{2,5}-\d{1,5}))?\]\s*(.*)$")
TOOL_CODE = re.compile(r"^\[([A-Z]{2,5}-\d{1,5})\]\s*(.*)$")
YOSYS_LINE = re.compile(r"^\s*(Warning|ERROR|Error):\s*(.*)$")
VERILATOR_LINE = re.compile(r"^%(Warning|Error)(?:-([A-Z0-9_]+))?:\s*(.+?):(\d+)(?::(\d+))?:\s*(.*)$")


def tool_name(step_id: str) -> str:
    return step_id.split(".", 1)[0].lower()


class Observer:
    """Turns what happens inside LibreLane into events.

    One step runs at a time in a Classic flow, so a single "current step" is enough; the
    flow never starts steps in parallel (`start_step_async` is not used by `SequentialFlow`).
    """

    def __init__(self, writer: EventWriter, steps: List[Dict[str, Any]], initial_metrics: Dict[str, Any]):
        self.w = writer
        self.order = [s["id"] for s in steps]
        self.order_set = set(self.order)
        self.reported: set = set()
        self.current: Optional[str] = None
        self.tool_diags = 0
        self.librelane_diags = 0
        self.warnings = 0
        self.metrics_seen: Dict[str, Any] = dict(initial_metrics)
        self.failed: Optional[str] = None
        self.deferred: List[str] = []
        self._lock = threading.Lock()

    # -- steps -------------------------------------------------------------------------

    def is_top_level(self, step: Any) -> bool:
        return self.current is None and step.id in self.order_set

    def skip_before(self, step_id: str, reason: str = "") -> None:
        """Reports every step before `step_id` that never started as skipped."""
        for sid in self.order:
            if sid == step_id:
                return
            if sid not in self.reported:
                self.reported.add(sid)
                self.w.step_finished(sid, "skipped", 0)

    def skip_rest(self) -> None:
        for sid in self.order:
            if sid not in self.reported:
                self.reported.add(sid)
                self.w.step_finished(sid, "skipped", 0)

    def begin(self, step: Any) -> None:
        with self._lock:
            self.skip_before(step.id)
            self.current = step.id
            self.tool_diags = 0
            self.librelane_diags = 0
            self.warnings = 0
            self.reported.add(step.id)
            self.w.step_started(step.id)

    def warn(self, step_id: str, message: str) -> None:
        """A warning from the shim itself (the step then ends as "warn")."""
        with self._lock:
            self.warnings += 1
            self.w.diagnostic(step_id, {"severity": "warning", "tool": "indie", "code": step_id, "message": message})

    def end(self, step: Any, state_out: Any, state_in: Any, started: float) -> None:
        with self._lock:
            metrics = {k: jsonable(v) for k, v in dict(state_out.metrics).items()}
            delta = {k: v for k, v in metrics.items() if k not in self.metrics_seen or self.metrics_seen[k] != v}
            self.metrics_seen = metrics
            self.emit_artifacts(step, state_out, state_in)
            outcome = "warn" if self.warnings else "ok"
            self.w.step_finished(
                step.id,
                outcome,
                int((time.time() - started) * 1000),
                {"extra": delta} if delta else None,
            )
            self.current = None

    def fail(self, step: Any, error: BaseException, started: float) -> None:
        with self._lock:
            deferred = type(error).__name__ == "DeferredStepError"
            message = str(error) or type(error).__name__
            log_path = self.excerpt_source(step)
            excerpt = tail(log_path, LOG_TAIL_LINES) if log_path else ""
            text = message
            if deferred:
                text += " (a deferred error: the flow continues, the run fails at the end)"
            if excerpt:
                text += f"\n--- last lines of {log_path} ---\n{excerpt}"
            diag: Dict[str, Any] = {
                "severity": "error",
                "tool": tool_name(step.id),
                "code": step.id,
                "message": text,
            }
            if log_path:
                diag["file"] = log_path
            self.w.diagnostic(step.id, diag)
            if log_path:
                self.w.artifact(step.id, "log", log_path)
            if self.failed is None:
                self.failed = step.id
            if deferred:
                self.deferred.append(step.id)
            self.w.step_finished(step.id, "fail", int((time.time() - started) * 1000))
            self.current = None

    @classmethod
    def excerpt_source(cls, step: Any) -> Optional[str]:
        """The file to quote when a step fails: its own log, or, for steps that start no process
        (the checkers: setup violations, DRC counts), the run's `error.log`, which LibreLane
        fills with error messages."""
        own = cls.log_path(step)
        if own and os.path.isfile(own):
            return own
        step_dir = getattr(step, "step_dir", None)
        if step_dir:
            for name in ("error.log", "flow.log"):
                path = os.path.join(os.path.dirname(step_dir), name)
                if os.path.isfile(path) and os.path.getsize(path) > 0:
                    return path
        return None

    @staticmethod
    def log_path(step: Any) -> Optional[str]:
        step_dir = getattr(step, "step_dir", None)
        if not step_dir:
            return None
        return os.path.join(step_dir, f"{slugify(step.id)}.log")

    # -- artifacts ---------------------------------------------------------------------

    def emit_artifacts(self, step: Any, state_out: Any, state_in: Any) -> None:
        before = dict(state_in) if state_in is not None else {}
        for key, value in dict(state_out).items():
            if value is None or before.get(key) == value:
                continue
            kind = ARTIFACT_KINDS.get(key)
            if kind is None:
                continue
            for path in flatten_paths(value):
                self.w.artifact(step.id, kind, path)
        log_path = self.log_path(step)
        if log_path and os.path.isfile(log_path):
            self.w.artifact(step.id, "log", log_path)
        step_dir = getattr(step, "step_dir", None)
        if step_dir:
            for kind, path in find_reports(step.id, step_dir):
                self.w.artifact(step.id, kind, path)

    # -- logging -----------------------------------------------------------------------

    def log_record(self, record: logging.LogRecord) -> None:
        step_id = self.current
        if step_id is None:
            return
        try:
            text = record.getMessage()
        except Exception:  # a broken format string must not kill the flow
            text = str(record.msg)
        level = record.levelname
        for line in text.splitlines() or [""]:
            line = line[:MAX_LOG_LINE]
            self.w.step_log(step_id, line)
            self.diagnose(step_id, level, line)

    def diagnose(self, step_id: str, level: str, line: str) -> None:
        if level in ("WARNING", "ERROR", "CRITICAL"):
            severity = "warning" if level == "WARNING" else "error"
            coded = TOOL_CODE.match(line)
            if coded:
                # A tool's warning that LibreLane re-logged ("[STA-1171] ..."): report it for
                # the tool, but do not let pad-library noise turn every step yellow.
                diag = {"severity": severity, "tool": tool_name(step_id), "code": coded.group(1), "message": coded.group(2)}
            else:
                if level == "WARNING":
                    self.warnings += 1
                diag = {"severity": severity, "tool": "librelane", "message": line}
            if self.librelane_diags < MAX_LIBRELANE_DIAGNOSTICS_PER_STEP:
                self.librelane_diags += 1
                self.w.diagnostic(step_id, diag)
            return
        if level != "SUBPROCESS" or self.tool_diags >= MAX_TOOL_DIAGNOSTICS_PER_STEP:
            return
        diag = parse_tool_line(step_id, line)
        if diag:
            self.tool_diags += 1
            self.w.diagnostic(step_id, diag)


def flatten_paths(value: Any) -> Iterable[str]:
    if isinstance(value, dict):
        for v in value.values():
            yield from flatten_paths(v)
    elif isinstance(value, (list, tuple)):
        for v in value:
            yield from flatten_paths(v)
    elif value is not None:
        yield str(value)


def parse_tool_line(step_id: str, line: str) -> Optional[Dict[str, Any]]:
    m = VERILATOR_LINE.match(line)
    if m:
        sev, code, path, lno, col, msg = m.groups()
        d: Dict[str, Any] = {
            "severity": "warning" if sev == "Warning" else "error",
            "tool": "verilator",
            "file": path,
            "line": int(lno),
            "message": msg,
        }
        if col:
            d["column"] = int(col)
        if code:
            d["code"] = code
        return d
    m = TOOL_LINE.match(line)
    if m:
        sev, code, msg = m.groups()
        d = {
            "severity": "error" if sev == "ERROR" else "warning",
            "tool": tool_name(step_id),
            "message": msg,
        }
        if code:
            d["code"] = code
        return d
    m = YOSYS_LINE.match(line)
    if m:
        sev, msg = m.groups()
        return {
            "severity": "warning" if sev == "Warning" else "error",
            "tool": tool_name(step_id),
            "message": msg,
        }
    return None


def tail(path: Optional[str], n: int) -> str:
    if not path:
        return ""
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            lines = f.read().splitlines()
    except OSError:
        return ""
    return "\n".join(line[:MAX_LOG_LINE] for line in lines[-n:])


def find_reports(step_id: str, step_dir: str) -> List[Tuple[str, str]]:
    """Report files of a finished step as (artifact kind, path)."""
    found: List[Tuple[str, str]] = []
    for root, _dirs, files in os.walk(step_dir):
        for name in sorted(files):
            path = os.path.join(root, name)
            kind = report_kind(step_id, os.path.relpath(path, step_dir).replace(os.sep, "/"))
            if kind:
                found.append((kind, path))
    return found


def report_kind(step_id: str, rel: str) -> Optional[str]:
    """The `indie_flow::artifact_kind` of a file in a step directory, or None.

    Names are those of LibreLane 3.1.0.dev6 on sky130 (docs/status/6A-librelane.md lists the
    files each one comes from). Only the files signoff and the UI open are reported: an STA
    step writes about 15 files per corner.
    """
    name = rel.rsplit("/", 1)[-1]
    if step_id.startswith("OpenROAD.STA"):
        if name in ("summary.rpt", "max.rpt", "min.rpt"):
            return "report_sta"
        if name == "power.rpt" and step_id == "OpenROAD.STAPostPNR":
            return "report_power"
        return None
    if name in ("antenna.rpt", "antenna_summary.rpt"):
        return "report_antenna"
    if name.startswith("drc.") and name.endswith((".rpt", ".lyrdb", ".json")):
        return "report_drc"
    if name.startswith("lvs.") and name.endswith((".rpt", ".json")):
        return "report_lvs"
    if name == "irdrop.rpt":
        return "report_ir"
    if name == "manufacturability.rpt":
        return "report_manufacturability"
    if name == "stat.rpt" and step_id == "Yosys.Synthesis":
        return "report_synth"
    if name.endswith(".png") and step_id == "KLayout.Render":
        return "render"
    return None


class StepHandler(logging.Handler):
    def __init__(self, observer: Observer):
        super().__init__(level=1)
        self.observer = observer

    def emit(self, record: logging.LogRecord) -> None:
        try:
            self.observer.log_record(record)
        except Exception:
            pass  # reporting must never break the flow


# --------------------------------------------------------------------------- small designs

FLOORPLAN = "OpenROAD.Floorplan"
# Rows and sites round the core down, and the margins are taken off it: aim a little above.
CORE_SLACK = 1.2


def pdn_min_core_um(config: Any) -> float:
    """The narrowest core the PDK's default power grid fits in: one set of straps (two straps and
    their spacing) with its offset on both sides (sky130: 2 * 16.32 + 2 * 1.6 + 1.7 um)."""

    def need(offset: str, width: str, spacing: str) -> float:
        o, w, s = config.get(offset), config.get(width), config.get(spacing)
        if o is None or w is None:
            return 0.0
        return 2 * float(o) + 2 * float(w) + float(s or 0)

    return max(need("PDN_VOFFSET", "PDN_VWIDTH", "PDN_VSPACING"), need("PDN_HOFFSET", "PDN_HWIDTH", "PDN_HSPACING"))


def small_design_util(config: Any, metrics: Any, grid: Any = None) -> Optional[Tuple[float, str]]:
    """A lower FP_CORE_UTIL for a design whose utilisation-sized core would be narrower than the
    power grid needs (OpenROAD PDN-0185 "Insufficient width ... to add straps"), with the warning
    to show; None when the core is wide enough or the person sized the die or grid themselves.
    LibreLane has no such adjustment (OpenLane 1 had FP_PDN_AUTO_ADJUST). `grid` is the flow's
    whole configuration: a step's own `config` holds only that step's variables, not PDN_*."""
    grid = config if grid is None else grid
    if str(config.get("FP_SIZING") or "relative") != "relative" or grid.get("PDN_CFG"):
        return None
    area, util = metrics.get("design__instance__area"), config.get("FP_CORE_UTIL")
    if not area or not util or float(area) <= 0 or float(util) <= 0:
        return None
    need = pdn_min_core_um(grid) * CORE_SLACK
    if need <= 0:
        return None
    aspect = float(config.get("FP_ASPECT_RATIO") or 1)  # height / width
    core = float(area) / (float(util) / 100)
    narrow = min(math.sqrt(core / aspect), math.sqrt(core * aspect))
    if narrow >= need:
        return None
    wanted = need * need * max(aspect, 1 / aspect)  # the core area whose narrow side is `need`
    new = max(0.01, math.floor(float(area) / wanted * 10000) / 100)
    message = (
        f"The design is small ({float(area):.0f} um2 of cells): at FP_CORE_UTIL {float(util):g} % its core "
        f"would be about {narrow:.0f} um across, narrower than this PDK's power grid needs "
        f"({need:.0f} um). This run uses FP_CORE_UTIL {new:g} % instead. To choose the size yourself, "
        'set FP_SIZING = "absolute" and DIE_AREA in [flow.config] of indie.toml.'
    )
    return new, message


# --------------------------------------------------------------------------- run


def install_step_hook(Step: Any, observer: Observer, flow_config: Any = None) -> Any:
    original = Step.start

    def start(step: Any, *args: Any, **kwargs: Any) -> Any:
        if not observer.is_top_level(step):
            # A CompositeStep (OpenROAD.RepairAntennas, ...) runs its parts through the same
            # method. They are not steps of the flow: their output belongs to the open step.
            return original(step, *args, **kwargs)
        observer.begin(step)
        started = time.time()
        try:
            state_in = step.state_in.result()
        except Exception:
            state_in = None
        if step.id == FLOORPLAN and state_in is not None and getattr(step, "config", None) is not None:
            adjust = small_design_util(step.config, getattr(state_in, "metrics", {}) or {}, flow_config)
            if adjust is not None:
                step.config = step.config.copy(FP_CORE_UTIL=Decimal(str(adjust[0])))
                observer.warn(step.id, adjust[1])
        try:
            state = original(step, *args, **kwargs)
        except BaseException as e:
            observer.fail(step, e, started)
            raise
        observer.end(step, state, state_in, started)
        return state

    Step.start = start
    return original


def terminate_children() -> None:
    try:
        import psutil

        for child in psutil.Process().children(recursive=True):
            try:
                child.terminate()
            except psutil.Error:
                pass
    except Exception:
        pass


def run(req: Request, writer: EventWriter) -> int:
    flow_cls, State, Step = recipe_flow(req)
    steps = describe_steps(flow_cls)
    ids = [s["id"] for s in steps]

    writer.flow_started(req.flow.lower(), req.run_dir, steps)

    def finish(ok: bool, summary: str, cancelled: bool = False) -> int:
        writer.flow_finished(ok, cancelled, summary)
        return 0

    for what, sid in [("from", req.from_step), ("to", req.to_step), *[("skip", s) for s in req.skip]]:
        if sid is not None and sid not in ids:
            raise ShimError(f"{what}: LibreLane's {req.flow} flow has no step '{sid}'")

    initial_state = State()
    if req.from_step and ids.index(req.from_step) > 0:
        if not req.resume_from:
            raise ShimError(f"starting at '{req.from_step}' needs an earlier run (resume_from)")
        try:
            if req.audit_checkpoint:
                validated_checkpoint(req, ids)
            initial_state, came_from = state_before(req.resume_from, ids, req.from_step, State)
        except (ImportError, OSError, ValueError, ShimError) as error:
            if not req.audit_checkpoint:
                raise
            record_checkpoint(req, {"reused": False, "reason": str(error)}, "checkpoint-result.json")
            req.from_step = None
            req.resume_from = None
        else:
            if req.audit_checkpoint:
                record_checkpoint(req, {"reused": True, "step": came_from, "parent": req.resume_from}, "checkpoint-result.json")
            sys.stderr.write(f"[indie] resuming with the state of '{came_from}' from {req.resume_from}\n")

    cancelled = threading.Event()

    def on_signal(signum: int, _frame: Any) -> None:
        cancelled.set()
        terminate_children()
        writer.flow_finished(False, True, "cancelled")
        os._exit(0)

    for sig in (signal.SIGTERM, signal.SIGINT):
        try:
            signal.signal(sig, on_signal)
        except (ValueError, OSError):
            pass

    try:
        from librelane.logging import options as ll_options
        from librelane.logging import register_additional_handler

        ll_options.set_show_progress_bar(False)
    except ImportError as e:
        raise ShimError(f"this LibreLane lacks the logging API the shim needs: {e}") from None

    observer = Observer(writer, steps, dict(initial_state.metrics) if initial_state else {})
    # Our handler replaces the rich console handlers: nothing of LibreLane reaches stdout.
    ll_logger = logging.getLogger("__librelane__")
    for handler in list(ll_logger.handlers):
        ll_logger.removeHandler(handler)
    register_additional_handler(StepHandler(observer))

    try:
        flow = flow_cls(
            recipe_config(req, flow_cls),
            pdk=req.pdk,
            pdk_root=req.pdk_root,
            scl=req.std_cell_lib,
            design_dir=req.design_dir,
        )
    except Exception as e:  # InvalidConfig, unknown PDK, ...
        observer.skip_rest()
        writer.diagnostic(
            "",
            {"severity": "error", "tool": "librelane", "message": f"{type(e).__name__}: {e}"},
        )
        return finish(False, f"LibreLane rejected the configuration: {e}")

    install_step_hook(Step, observer, getattr(flow, "config", None))

    runs_root = os.path.join(os.path.abspath(req.design_dir), "runs")
    run_dir = os.path.abspath(req.run_dir)
    kwargs: Dict[str, Any] = {}
    if run_dir.startswith(runs_root + os.sep):
        kwargs["tag"] = os.path.relpath(run_dir, runs_root).replace(os.sep, "/")
    else:
        kwargs["_force_run_dir"] = run_dir

    error: Optional[BaseException] = None
    try:
        flow.start(
            with_initial_state=initial_state,
            frm=req.from_step,
            to=req.to_step,
            skip=req.skip or None,
            **kwargs,
        )
    except BaseException as e:  # FlowError and friends: the failing step was already reported
        error = e

    observer.skip_rest()
    if error is None:
        if req.audit_checkpoint and req.recipe is None and not req.from_step and not req.to_step and not req.skip:
            proofs = {}
            for restart in CHECKPOINT_SETTINGS.keys() & set(ids):
                try:
                    proofs[restart] = checkpoint_proof(req, ids, req.run_dir, restart)
                except (ImportError, OSError, ValueError, ShimError) as proof_error:
                    sys.stderr.write(f"[indie] checkpoint for {restart} unavailable: {proof_error}\n")
            try:
                record_checkpoint(req, proofs, "checkpoint-proof.json")
            except OSError as proof_error:
                sys.stderr.write(f"[indie] checkpoint unavailable: {proof_error}\n")
        return finish(True, "flow complete")
    if observer.failed is None:
        writer.diagnostic(
            "",
            {"severity": "error", "tool": "librelane", "message": f"{type(error).__name__}: {error}"},
        )
        return finish(False, f"the flow stopped: {error}")
    summary = f"step {observer.failed} failed"
    if len(observer.deferred) > 1:
        summary = f"{len(observer.deferred)} checks failed (first: {observer.failed})"
    return finish(False, summary)


def list_steps(flow_name: str) -> int:
    Flow, _State, _Step = import_librelane()
    flow_cls = find_flow_class(Flow, flow_name)
    try:
        from librelane.__version__ import __version__ as version
    except ImportError:
        version = "unknown"
    json.dump(
        {"flow": flow_name, "librelane": version, "steps": describe_steps(flow_cls)},
        sys.stdout,
        indent=2,
    )
    sys.stdout.write("\n")
    return 0


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(prog="run_librelane.py", description=__doc__.split("\n")[0])
    parser.add_argument("--request", help="request JSON written by indie-flow")
    parser.add_argument("--list-steps", action="store_true", help="print the flow's steps as JSON and exit")
    parser.add_argument("--flow", default=FLOW_NAME, help="with --list-steps: the flow (default Classic)")
    args = parser.parse_args(argv)
    try:
        prepare_environment()
        if args.list_steps:
            return list_steps(args.flow)
        if not args.request:
            parser.error("--request is required")
        req = load_request(args.request)
        writer = EventWriter.claim_stdout()
        return run(req, writer)
    except ShimError as e:
        sys.stderr.write(f"indie-shim: {e}\n")
        return 3
