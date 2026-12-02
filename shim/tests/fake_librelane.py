"""A small stand-in for the parts of LibreLane's API the shim uses (LibreLane is mocked).

The fake mirrors what the real 3.1.0.dev6 does where the shim depends on it: `Step.start`
returns a new `State`, steps are listed in `Flow.Steps`, `Flow.start` takes `with_initial_state`,
`tag`, `frm`, `to`, `skip`, step directories are `<ordinal>-<slug>` below the run directory,
and a step can raise `DeferredStepError` without stopping the flow.
"""

from __future__ import annotations

import json
import logging
import os
import sys
import types
from concurrent.futures import Future


class StepError(RuntimeError):
    pass


class DeferredStepError(StepError):
    pass


class State(dict):
    @property
    def metrics(self):
        return self.get("metrics", {})

    def dumps(self):
        return json.dumps(self, default=str)

    @classmethod
    def loads(cls, text):
        return cls(json.loads(text))


def slug(value):
    return value.lower().replace(".", "-")


def _done(value):
    f = Future()
    f.set_result(value)
    return f


class Step:
    """The real `Step.start` is the method every step goes through; the shim patches it."""

    def start(self, *a, **kw):
        return self.run_impl(*a, **kw)


def make_step(step_id, name, produces=None, metrics=None, fail=None, log_lines=(), doc=None, children=()):
    """A fake step class. `run_impl` plays the role of the real step's run + bookkeeping."""

    class _Step(Step):
        id = step_id
        __doc__ = doc or f"{name}.\n\nLonger text."

        def __init__(self, config=None, state_in=None):
            self.state_in = state_in if isinstance(state_in, Future) else _done(state_in)
            self.step_dir = None

        def run_impl(self, toolbox=None, step_dir=None, **kwargs):
            self.step_dir = step_dir
            os.makedirs(step_dir, exist_ok=True)
            state_in = self.state_in.result()
            log = logging.getLogger("__librelane__")
            for level, text in log_lines:
                log.log(logging.getLevelName(level), text)
            if getattr(type(self), "writes_log", True):
                with open(os.path.join(step_dir, f"{slug(step_id)}.log"), "w") as f:
                    f.write(chr(10).join(["line 1", "line 2", "boom here"]) + chr(10))
            if fail:
                raise fail
            # a CompositeStep runs its parts through Step.start, with ids that are not in the flow
            current = state_in
            for i, child_cls in enumerate(children):
                child = child_cls(None, current)
                current = child.start(toolbox=None, step_dir=os.path.join(step_dir, f"sub{i}"))
            out = State(current)
            out.update(produces or {})
            m = dict(current.metrics)
            m.update(metrics or {})
            out["metrics"] = m
            with open(os.path.join(step_dir, "state_out.json"), "w") as f:
                f.write(out.dumps())
            return out

    _Step.name = name
    return _Step


def install(steps, gating=None, flow_name="Classic", init_error=None):
    """Registers a fake `librelane` in sys.modules; returns the fake Flow class."""
    for key in [k for k in sys.modules if k == "librelane" or k.startswith("librelane.")]:
        del sys.modules[key]

    flows = types.ModuleType("librelane.flows")
    state_mod = types.ModuleType("librelane.state")
    steps_mod = types.ModuleType("librelane.steps")
    log_mod = types.ModuleType("librelane.logging")
    ver_mod = types.ModuleType("librelane.__version__")
    root = types.ModuleType("librelane")

    class FlowError(RuntimeError):
        pass

    class Classic:
        Steps = list(steps)
        gating_config_vars = gating or {}
        calls = []

        class factory:
            @staticmethod
            def get(name):
                return Classic if name == flow_name else None

            @staticmethod
            def list():
                return [flow_name]

        def __init__(self, config, pdk=None, pdk_root=None, scl=None, design_dir=None):
            if init_error:
                raise init_error
            Classic.calls.append(("init", config, pdk, pdk_root, scl, design_dir))
            self.design_dir = design_dir
            self.config = {"RUN_CTS": True}

        def start(self, with_initial_state=None, tag=None, frm=None, to=None, skip=None, **kw):
            run_dir = kw.get("_force_run_dir") or os.path.join(self.design_dir, "runs", tag)
            os.makedirs(run_dir, exist_ok=True)
            Classic.calls.append(("start", tag, frm, to, skip, with_initial_state))
            state = with_initial_state if with_initial_state is not None else State()
            executing = frm is None
            ordinal = 1
            deferred = []
            for cls in self.Steps:
                step = cls(self.config, state)
                if frm == cls.id:
                    executing = True
                if executing and cls.id not in (skip or []):
                    d = os.path.join(run_dir, f"{ordinal:02d}-{slug(cls.id)}")
                    ordinal += 1
                    try:
                        state = step.start(toolbox=None, step_dir=d)
                    except DeferredStepError as e:
                        deferred.append(str(e))
                    except StepError as e:
                        raise FlowError(str(e)) from None
                if to == cls.id:
                    executing = False
            if deferred:
                raise FlowError("One or more deferred errors were encountered:\n" + "\n".join(deferred))
            return state

    flows.Flow = Classic
    flows.FlowError = FlowError
    state_mod.State = State
    steps_mod.Step = Step
    steps_mod.StepError = StepError

    class options:
        shown = True

        @classmethod
        def set_show_progress_bar(cls, show):
            cls.shown = show

    logging.addLevelName(12, "SUBPROCESS")
    logging.addLevelName(15, "VERBOSE")
    log_logger = logging.getLogger("__librelane__")
    log_logger.setLevel(1)
    log_logger.propagate = False

    def register_additional_handler(h):
        log_logger.addHandler(h)

    log_mod.options = options
    log_mod.register_additional_handler = register_additional_handler
    ver_mod.__version__ = "3.1.0.fake"
    root.__version__ = "3.1.0.fake"
    root.flows, root.state, root.steps, root.logging = flows, state_mod, steps_mod, log_mod
    sys.modules.update(
        {
            "librelane": root,
            "librelane.flows": flows,
            "librelane.state": state_mod,
            "librelane.steps": steps_mod,
            "librelane.logging": log_mod,
            "librelane.__version__": ver_mod,
        }
    )
    Classic.calls = []
    return Classic
