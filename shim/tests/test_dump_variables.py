"""dump_variables.py: type descriptors and the variable -> step table (no LibreLane needed)."""

import dataclasses
import enum
import os
import sys
import typing
from decimal import Decimal

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))

from indie_shim import dump_variables as dv  # noqa: E402


class Color(enum.Enum):
    RED = 1
    BLUE = 2


@dataclasses.dataclass
class Pt:
    x: Decimal
    name: str


def test_type_descriptors():
    t = dv.type_descriptor
    assert t(bool) == "bool" and t(int) == "int" and t(Decimal) == "number" and t(str) == "string"
    assert t(typing.Optional[Decimal]) == {"optional": "number"}
    assert t(typing.Optional[typing.List[str]]) == {"optional": {"list": "string"}}
    assert t(typing.Tuple[Decimal, Decimal]) == {"tuple": ["number", "number"]}
    assert t(typing.Dict[str, int]) == {"dict": ["string", "int"]}
    assert t(Color) == {"enum": ["RED", "BLUE"]}
    assert t(typing.Literal["a", "b"]) == {"enum": ["a", "b"]}
    assert t(Pt) == {"object": {"x": "number", "name": "string"}}
    assert t(typing.Union[int, str]) == {"union": ["int", "string"]}


def test_values_are_json():
    assert dv.value_json(Decimal("2.5")) == 2.5
    assert dv.value_json(Decimal("40")) == 40
    assert dv.value_json(Color.BLUE) == "BLUE"
    assert dv.value_json([Decimal(1), None]) == [1, None]


class Var:
    def __init__(self, name, tp=int, default=None, units=None, pdk=False):
        self.name, self.type, self.default, self.units, self.pdk = name, tp, default, units, pdk
        self.description = "Some\n   text."
        self.deprecated_names = ["OLD", ("OLDER", len)]


def step(sid, *names):
    return type("S", (), {"id": sid, "config_vars": [Var(n) for n in names]})


def test_variable_to_steps_follows_the_flow_order():
    flow = type(
        "F",
        (),
        {
            "Steps": [step("A.One", "X", "Y"), step("B.Two", "Y"), step("C.Three")],
            "config_vars": [Var("RUN_C")],
            "gating_config_vars": {"C.*": ["RUN_C"]},
        },
    )
    out = {v["name"]: v for v in dv.describe_variables(flow, option_names={"X"}, common=[Var("PDKVAR")])}
    assert out["Y"]["steps"] == ["A.One", "B.Two"]
    assert out["RUN_C"]["steps"] == ["C.Three"]
    assert out["X"]["global"] and not out["Y"]["global"]
    assert out["PDKVAR"]["steps"] == []
    assert out["X"]["description"] == "Some text."
    assert out["X"]["deprecated_names"] == ["OLD", "OLDER"]
