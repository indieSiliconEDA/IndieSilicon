"""Dumps LibreLane's configuration variables (name, type, default, description, units, steps) as JSON.

Task 6D. The output is committed as `shim/data/librelane_variables.json` and embedded in
`indie-flow` (`variables.rs`), so `indie flow vars` and the app's config editor work without
LibreLane installed. Regenerate it when the pinned LibreLane version changes:

    python3 shim/indie_shim/dump_variables.py [--flow Classic] > shim/data/librelane_variables.json

Only variables that a step of the flow (or the flow itself) declares are listed, which is what
LibreLane accepts in a `config.json` for that flow. Which steps use a variable comes from the
step classes' `config_vars`, plus the flow's `gating_config_vars` (the `RUN_*` switches). The
module imports nothing from LibreLane at import time, so the type converter is unit-tested
without it.

Type descriptors (the JSON form of the Python type):
    "bool" | "int" | "number" | "string" | "path"
    {"enum": [names]}               LibreLane takes the member name
    {"list": T} {"tuple": [T...]} {"dict": [K, V]}
    {"optional": T}                 Optional[T]: null is allowed
    {"union": [T...]}
    {"object": {field: T}}          a dataclass
    "any"                           anything else
"""

from __future__ import annotations

import argparse
import dataclasses
import enum
import fnmatch
import json
import sys
import typing
from decimal import Decimal
from pathlib import Path
from typing import Any, Dict, List

NONE_TYPE = type(None)


def type_descriptor(tp: Any) -> Any:
    """The JSON descriptor of a Python type as LibreLane's `Variable.type` uses them."""
    if tp is Any or tp is None:
        return "any"
    if tp is bool:
        return "bool"
    if tp is int:
        return "int"
    if tp is float or tp is Decimal:
        return "number"
    if tp is str:
        return "string"
    if isinstance(tp, type) and (issubclass(tp, Path) or tp.__name__ == "Path"):  # librelane's Path is not pathlib's
        return "path"
    if typing.get_origin(tp) is typing.Literal:
        return {"enum": [str(a) for a in typing.get_args(tp)]}
    if isinstance(tp, type) and issubclass(tp, enum.Enum):
        return {"enum": [m.name for m in tp]}
    if dataclasses.is_dataclass(tp) and isinstance(tp, type):
        hints = typing.get_type_hints(tp)
        return {"object": {f.name: type_descriptor(hints.get(f.name, Any)) for f in dataclasses.fields(tp)}}
    origin = typing.get_origin(tp)
    args = typing.get_args(tp)
    if origin is typing.Union or (origin is not None and getattr(origin, "__name__", "") == "UnionType"):
        rest = [a for a in args if a is not NONE_TYPE]
        inner = type_descriptor(rest[0]) if len(rest) == 1 else {"union": [type_descriptor(a) for a in rest]}
        return {"optional": inner} if len(rest) != len(args) else inner
    if origin in (list, typing.List):
        return {"list": type_descriptor(args[0]) if args else "any"}
    if origin in (tuple, typing.Tuple):
        return {"tuple": [type_descriptor(a) for a in args if a is not Ellipsis]}
    if origin in (dict, typing.Dict):
        return {"dict": [type_descriptor(a) for a in args] if len(args) == 2 else ["any", "any"]}
    return "any"


def value_json(value: Any) -> Any:
    """A default value as JSON (Decimal and Path have no JSON form; enums go by member name)."""
    if isinstance(value, bool) or value is None or isinstance(value, (int, str)):
        return value
    if isinstance(value, (Decimal, float)):
        if value != value or value in (float("inf"), float("-inf")):
            return str(value)
        return int(value) if value == int(value) and abs(value) < 2**53 else float(value)
    if isinstance(value, enum.Enum):
        return value.name
    if isinstance(value, (Path, getattr(sys.modules.get("librelane.common.types"), "Path", Path))):
        return str(value)
    if dataclasses.is_dataclass(value) and not isinstance(value, type):
        return {f.name: value_json(getattr(value, f.name)) for f in dataclasses.fields(value)}
    if isinstance(value, dict):
        return {str(k): value_json(v) for k, v in value.items()}
    if isinstance(value, (list, tuple, set, frozenset)):
        return [value_json(v) for v in value]
    return str(value)


def gated_by(flow_cls: Any) -> Dict[str, List[str]]:
    """Variable name -> step ids it switches (`RUN_CTS` -> `OpenROAD.CTS`)."""
    ids = [s.id for s in flow_cls.Steps]
    out: Dict[str, List[str]] = {}
    for pattern, names in (getattr(flow_cls, "gating_config_vars", None) or {}).items():
        for sid in ids:
            if sid == pattern or fnmatch.fnmatch(sid.lower(), pattern.lower()):
                for n in names:
                    out.setdefault(n, []).append(sid)
    return out


def describe_variables(flow_cls: Any, option_names: Any = (), common: Any = ()) -> List[Dict[str, Any]]:
    """Variables of a flow class, in the order of the first step that declares them.

    `option_names` are the config-level variables (`DIE_AREA`, `CLOCK_PERIOD`, `MACROS`, ...): every
    step may read them, so they are marked `global` and a change invalidates the whole flow, whatever
    steps happen to declare them. `common` are further config-level variables (the PDK's
    constraints); steps that declare none of them leave `steps` empty.
    """
    order = [s.id for s in flow_cls.Steps]
    found: Dict[str, Dict[str, Any]] = {}

    def add(var: Any, step_ids: List[str]) -> None:
        entry = found.get(var.name)
        if entry is None:
            entry = found[var.name] = {
                "name": var.name,
                "type": type_descriptor(var.type),
                "default": value_json(var.default),
                "description": " ".join((var.description or "").split()),
                "units": var.units,
                "pdk": bool(var.pdk),
                "deprecated_names": [n if isinstance(n, str) else n[0] for n in var.deprecated_names],
                "global": var.name in option_names,
                "steps": [],
            }
        for sid in step_ids:
            if sid not in entry["steps"]:
                entry["steps"].append(sid)

    for cls in flow_cls.Steps:
        for var in cls.config_vars:
            add(var, [cls.id])
    gates = gated_by(flow_cls)
    for var in getattr(flow_cls, "config_vars", None) or []:
        add(var, gates.get(var.name, []))
    for var in common:
        add(var, [])
    for entry in found.values():
        entry["steps"].sort(key=order.index)
    return list(found.values())


def dump(flow_name: str) -> Dict[str, Any]:
    from librelane.flows import Flow

    flow_cls = Flow.factory.get(flow_name)
    if flow_cls is None:
        raise SystemExit(f"LibreLane has no flow named '{flow_name}'")
    try:
        from librelane.__version__ import __version__ as version
    except ImportError:
        version = "unknown"
    import librelane.config.flow as cf

    skip = {v.name for v in cf.scl_variables} | {v.name for v in cf.pad_variables}
    options = {v.name for v in cf.option_variables}
    common = [v for v in cf.flow_common_variables if v.name not in skip]
    return {
        "flow": flow_name,
        "librelane": version,
        "steps": [s.id for s in flow_cls.Steps],
        "variables": describe_variables(flow_cls, options, common),
    }


def main(argv: List[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--flow", default="Classic")
    args = parser.parse_args(argv)
    json.dump(dump(args.flow), sys.stdout, indent=1)  # ASCII only: units hold a micro sign
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
